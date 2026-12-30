// Changing the master password, vault reset and auth server management still
// have no screen.
#![allow(dead_code)]

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use chrono::Utc;
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::constants::{
    CURRENT_PAYLOAD_VERSION, CURRENT_STORAGE_VERSION, KNOWN_HOSTS_FILE_NAME, MANIFEST_FILE_NAME,
    MUTATIONS_FILE_NAME, NOTES_FILE_NAME, OPENPTL_FILE_NAME, PROFILE_FILE_NAME,
    STORAGE_FILE_EXTENSION,
};
use crate::libs::cancel::{CancelOnDrop, CancelToken};
use crate::libs::models::{
    AppSettings, AuthServer, ConnectionProfile, KeychainEntry, ManifestBinPayload, Note,
    NotesBinPayload, ProfileBinPayload, SecretString, SyncMetadata, VaultPayload, VaultStatus,
    WindowState,
};

mod additions;
mod agent_access;
mod apps;
mod auto_sync;
mod browser_pairings;
mod connection_options;
mod crypto;
mod files;
mod groups;
mod helpers;
mod known_hosts;
mod ledger;
mod lifecycle;
mod mutations;
mod notes;
mod passkeys;
mod persistence;
mod records;
pub mod registry;
mod session;
mod site_archive;
mod site_logins;
mod storage;
mod sync_target;
mod workspace_saves;

pub use additions::Additions;
pub use browser_pairings::BrowserPairing;
pub(crate) use crypto::*;
pub use crypto::{remote_aad, KdfParams, RemoteObjectKind};
pub(crate) use helpers::*;
pub use site_archive::{OldPassword, TrashedLogin};
pub use site_logins::{normalize_site, replace_sites, sites_are_exact};
pub(crate) use storage::*;

/// Identity of the open session, with the token that brings it down.
///
/// The `Drop` cancels: locking, switching vaults or shutting down the application
/// interrupts the round without depending on anyone remembering to cancel.
#[derive(Debug)]
struct SessionGuard {
    id: uuid::Uuid,
    cancel: CancelOnDrop,
}

impl SessionGuard {
    fn new() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            cancel: CancelOnDrop::new(CancelToken::new()),
        }
    }

    fn token(&self) -> CancelToken {
        self.cancel.token()
    }
}
pub use ledger::LedgerInfo;
pub use lifecycle::MIN_MASTER_PASSWORD;
pub use session::SyncSession;

pub use registry::VaultRegistry;

// No `Clone`: the session is unique per open vault, and cloning the runtime
// would duplicate the proof of possession.
#[derive(Debug, Default)]
struct VaultRuntime {
    unlocked: bool,
    /// Master key in the clear only while the vault is open.
    master: Option<Zeroizing<[u8; 32]>>,
    kdf: Option<KdfParams>,
    payload: Option<VaultPayload>,
    created_at: Option<i64>,
    /// Blocks capture while the vault is being rewritten from the log:
    /// without it, materializing would generate mutations describing what had just
    /// arrived from another device.
    materializing: bool,
    /// Proof that this vault is unlocked. Switching vaults or locking
    /// drops the session, and with it any sync round in flight.
    session: Option<SessionGuard>,
    /// Fires only on locking. `session` will not do for this: cancelling a
    /// sync round also swaps it.
    open: Option<CancelOnDrop>,
}

pub struct VaultManager {
    storage_root: PathBuf,
    openptl_path: PathBuf,
    profile_path: PathBuf,
    manifest_path: PathBuf,
    known_hosts_path: PathBuf,
    known_hosts_bin_path: PathBuf,
    notes_path: PathBuf,
    mutations_path: PathBuf,
    runtime: VaultRuntime,
}

/// The master key wrapped by the key derived from the password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedKey {
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
}

/// Header of the vault, in `openptl.bin`. It is not encrypted, but the wrapper's AEAD
/// authenticates the KDF parameters, so tampering with them invalidates the wrapper
/// instead of making an attack cheaper.
///
/// There is no key verifier: unwrapping is the verification.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpenPtlBin {
    version: u32,
    kdf: KdfParams,
    wrapped_key: WrappedKey,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EncryptedBin {
    version: u32,
    nonce: [u8; 24],
    ciphertext: Vec<u8>,
    updated_at: i64,
}

impl VaultManager {
    /// Opens the vault that lives in a directory. Whoever chooses the directory is the
    /// `VaultRegistry`: the manager does not know other vaults exist, which
    /// keeps each one isolated from the rest.
    pub fn open_at(storage_root: std::path::PathBuf) -> Result<Self> {
        fs::create_dir_all(&storage_root)
            .with_context(|| format!("Failed to create directory {}", storage_root.display()))?;

        Ok(Self {
            openptl_path: storage_root.join(OPENPTL_FILE_NAME),
            profile_path: storage_root.join(PROFILE_FILE_NAME),
            manifest_path: storage_root.join(MANIFEST_FILE_NAME),
            known_hosts_path: storage_root.join("known_hosts"),
            known_hosts_bin_path: storage_root.join(KNOWN_HOSTS_FILE_NAME),
            notes_path: storage_root.join(NOTES_FILE_NAME),
            mutations_path: storage_root.join(MUTATIONS_FILE_NAME),
            storage_root,
            runtime: VaultRuntime::default(),
        })
    }

    /// Folder where the vault's encrypted files live.
    pub fn storage_path(&self) -> PathBuf {
        self.storage_root.clone()
    }

    pub fn status(&self) -> Result<VaultStatus> {
        let initialized = self.vault_initialized();
        let recoverable = self.openptl_exists() && !initialized;

        Ok(VaultStatus {
            initialized,
            locked: !self.runtime.unlocked,
            recoverable,
        })
    }
}

#[cfg(test)]
mod crypto_tests;
#[cfg(test)]
mod groups_tests;
#[cfg(test)]
mod isolation_tests;
#[cfg(test)]
mod ledger_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod site_logins_tests;
#[cfg(test)]
mod sync_target_tests;
#[cfg(test)]
mod tests;
