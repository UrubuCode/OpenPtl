//! Vault synchronization through a mutation log, with Google Drive or
//! GitHub as the destination.
//!
//! Drive offers no compare-and-swap, so nothing shared is rewritten: each
//! change becomes an immutable file and convergence comes from the logical
//! clock inside the payload, not from arrival order.
//!
//! Recovery on a new device (`probe_remote`, `read_remote_header`) and removal
//! of the existing remote backup exist in the domain but have no screen yet.
#![allow(dead_code)]

use crate::libs::cancel::CancelToken;
use crate::libs::secret_store;
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Key, Nonce,
};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    sync::{Mutex as StdMutex, OnceLock},
};
use uuid::Uuid;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use tokio::net::TcpListener;

use crate::{
    constants::{
        APP_KEYRING_SERVICE, AUTH_CALLBACK_TIMEOUT, AUTH_SERVERS_TIMEOUT, AUTH_SERVERS_URL,
        DRIVE_FOLDER_MIME_TYPE, DRIVE_ROOT_FOLDER_NAME, DRIVE_TOP_PARENT_ID, KEYRING_REFRESH_TOKEN,
        KEYRING_USER_EMAIL, KEYRING_USER_NAME, KEYRING_USER_PICTURE, MUTATION_SCHEMA_VERSION,
        RELEASE_USER_AGENT, STORAGE_FILE_EXTENSION,
    },
    libs::models::{
        AuthServer, BackendMessage, SyncDestination, SyncLoggedUser, SyncState, SyncTarget,
    },
    libs::mutations::{MutationBatch, RemoteHeader, RemoteSnapshot, SchemaProbe},
    libs::vault::{decrypt_remote_blob, encrypt_remote_blob, remote_aad, RemoteObjectKind},
};

mod auth;
mod drive;
mod drive_store;
mod github;
mod github_auth;
#[cfg(test)]
mod github_auth_tests;
mod github_model;
#[cfg(test)]
mod github_tests;
#[cfg(test)]
mod memory;
mod operations;
mod remote;
mod reporter;
mod servers;
mod steps;
#[cfg(test)]
mod steps_tests;
mod store;

use auth::LoginSecrets;
pub use github_auth::install_url as github_install_url;
pub use operations::{clear_local_auth_at, logged_user_at};
pub use reporter::Reporter;
pub use servers::{fetch_extensions, fetch_official_servers};

pub(crate) use auth::*;
pub(crate) use drive::*;
pub(crate) use drive_store::DriveStore;
pub(crate) use github::GitHubStore;
pub(crate) use remote::*;
pub use steps::RemoteFetch;
pub(crate) use store::RemoteStore;

static PENDING_AUTH_CLIENT_ID: OnceLock<StdMutex<Option<String>>> = OnceLock::new();
static AUTH_ENDPOINTS: OnceLock<StdMutex<(String, Vec<String>)>> = OnceLock::new();

fn pending_client_id_store() -> &'static StdMutex<Option<String>> {
    PENDING_AUTH_CLIENT_ID.get_or_init(|| StdMutex::new(None))
}

fn auth_endpoints_store() -> &'static StdMutex<(String, Vec<String>)> {
    AUTH_ENDPOINTS.get_or_init(|| StdMutex::new((String::new(), Vec::new())))
}

/// Remembers which auth server to use. The Drive operations renew the token
/// on their own, and passing the address on every call would only spread the
/// same piece of data across the whole facade.
pub(crate) fn set_auth_endpoints(address: String, fallbacks: Vec<String>) {
    if let Ok(mut guard) = auth_endpoints_store().lock() {
        *guard = (address, fallbacks);
    }
}

pub(crate) fn auth_endpoints() -> (String, Vec<String>) {
    auth_endpoints_store()
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

fn cancelled_state() -> SyncState {
    SyncState::idle("sync_cancelled")
}

/// State the interface shows after a cancellation.
pub fn cancelled_sync_state() -> SyncState {
    cancelled_state()
}

#[derive(Default)]
pub struct SyncManager {
    /// Destination of the next operations. Whoever chooses is the open vault; the
    /// default is Drive.
    target: SyncTarget,
}

/// Publishes the progress of a long step. The label already arrives ready to
/// be displayed.
fn report_progress(
    reporter: &Reporter,
    stage: &str,
    current_file: Option<&str>,
    processed: usize,
    total: usize,
) {
    let label = match current_file {
        Some(name) => format!("{stage}: {name}"),
        None => stage.to_owned(),
    };
    reporter.progress(&label, processed.min(total) as u32, total as u32);
}
