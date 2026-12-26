//! Local channel through which the browser extension talks to the application.
//!
//! The one that connects is the `openptl-native-host` bridge, but any program
//! of the same user can connect too. Only the vault state and the pairing go
//! through in the clear; everything else requires the encrypted channel
//! (`libs::browser_channel`).

mod approval;
mod burst;
mod calls;
#[cfg(test)]
mod channel_tests;
mod enrolment;
#[cfg(test)]
mod first_unlock_tests;
mod items;
mod known;
mod pairing;
mod passkeys;
#[cfg(test)]
mod passkeys_tests;
mod requests;
mod server;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use p256::SecretKey;
use zeroize::Zeroizing;

use super::api::ApiHost;
use super::idle::IdleClock;
use super::Backend;
use crate::constants::{APP_KEYRING_SERVICE, KEYRING_BROWSER_IDENTITY, KEYRING_BROWSER_KNOWN};
use crate::libs::browser_channel::new_key;
use crate::libs::browser_link::channel_path;
use crate::libs::journal::Journal;
use crate::libs::models::SecretString;
use crate::libs::secret_store;
use crate::libs::vault::{BrowserPairing, VaultManager};

/// What the channel server and the interface share.
pub(super) struct BrowserLink {
    vault: Arc<Mutex<VaultManager>>,
    idle: Arc<IdleClock>,
    journal: Journal,
    /// The application's permanent key. It lives in the system keychain, not
    /// in the vault, because the extension needs to recognize the application
    /// while it is locked.
    identity: OnceLock<SecretKey>,
    /// Keychain entry: one per data directory.
    identity_name: String,
    known: known::KnownExtensions,
    pending: Mutex<Option<pairing::Pending>>,
    approval: Mutex<Option<approval::Approval>>,
    presence: Mutex<Option<passkeys::Presence>>,
    /// Consecutive wrong passwords coming from the browser.
    failures: Mutex<u32>,
    /// Grows with every login the extension changes.
    revision: AtomicU64,
    /// How many distinct passwords went out recently, without being seen.
    burst: burst::BurstGuard,
    /// The way back to the route layer. See `backend::api`.
    api: ApiHost,
}

impl BrowserLink {
    pub(super) fn new(
        vault: Arc<Mutex<VaultManager>>,
        idle: Arc<IdleClock>,
        journal: Journal,
        storage_root: &Path,
    ) -> Self {
        let channel = channel_path(storage_root);
        Self {
            vault,
            idle,
            journal,
            identity: OnceLock::new(),
            identity_name: format!("{KEYRING_BROWSER_IDENTITY}:{}", channel.display()),
            known: known::KnownExtensions::new(format!(
                "{KEYRING_BROWSER_KNOWN}:{}",
                channel.display()
            )),
            pending: Mutex::new(None),
            approval: Mutex::new(None),
            presence: Mutex::new(None),
            failures: Mutex::new(0),
            revision: AtomicU64::new(0),
            burst: burst::BurstGuard::default(),
            api: ApiHost::default(),
        }
    }

    /// The way back to the route layer, for the conversation to serve calls.
    pub(super) fn api(&self) -> &ApiHost {
        &self.api
    }

    /// Forgets how many passwords went out recently. Called when locking.
    pub(super) fn forget_burst(&self) {
        self.burst.forget();
    }

    fn vault(&self) -> Result<MutexGuard<'_, VaultManager>> {
        self.vault
            .lock()
            .map_err(|_| anyhow!("Vault state became inconsistent"))
    }

    /// When in doubt, locked.
    fn is_open(&self) -> bool {
        self.vault()
            .and_then(|vault| vault.status())
            .is_ok_and(|status| status.initialized && !status.locked)
    }

    fn identity(&self) -> Result<&SecretKey> {
        if let Some(key) = self.identity.get() {
            return Ok(key);
        }
        let key = match secret_store::get(APP_KEYRING_SERVICE, &self.identity_name) {
            Ok(stored) => {
                let bytes = Zeroizing::new(STANDARD.decode(Zeroizing::new(stored).as_bytes())?);
                SecretKey::from_slice(&bytes)
                    .map_err(|_| anyhow!("Browser identity unreadable in the keychain"))?
            }
            Err(_) => {
                let key = new_key();
                let bytes = Zeroizing::new(key.to_bytes().to_vec());
                let encoded = Zeroizing::new(STANDARD.encode(bytes.as_slice()));
                secret_store::set(APP_KEYRING_SERVICE, &self.identity_name, &encoded)
                    .context("The system keychain is required for the extension")?;
                key
            }
        };
        Ok(self.identity.get_or_init(|| key))
    }
}

impl Backend {
    /// Starts listening. Without the channel the application keeps working.
    pub(super) fn serve_browser(&self, storage_root: &Path) {
        let link = Arc::clone(&self.browser);
        let path = channel_path(storage_root);
        self.runtime.spawn(async move {
            let journal = link.journal.clone();
            if let Err(error) = server::serve(path, link).await {
                journal.warning(format!("Browser integration turned off: {error}"));
            }
        });
    }

    /// Browser waiting for the user to type the code, if any.
    pub fn browser_pairing_pending(&self) -> Option<String> {
        self.browser.pending_browser()
    }

    pub fn browser_pairing_confirm(&self, code: &str) -> Result<()> {
        self.browser.confirm(code)
    }

    pub fn browser_pairing_refuse(&self) {
        self.browser.refuse();
    }

    /// Login from another site that the extension wants, if there is a request.
    pub fn browser_asked(&self) -> Option<String> {
        self.browser.asked()
    }

    pub fn browser_answer(&self, allow: bool) {
        self.browser.answer_approval(allow);
    }

    /// Verification a site demands: the request and the error of the last attempt.
    pub fn browser_presence(&self) -> Option<(String, String)> {
        self.browser.presence_asked()
    }

    /// Checks the password off the interface thread and calls `done` when finished.
    pub fn browser_presence_verify(
        &self,
        password: SecretString,
        done: impl FnOnce() + Send + 'static,
    ) {
        let link = Arc::clone(&self.browser);
        self.runtime.spawn_blocking(move || {
            link.presence_verify(&password);
            done();
        });
    }

    pub fn browser_presence_refuse(&self) {
        self.browser.presence_refuse();
    }

    /// Changes when the extension touches the logins: the window rereads the list.
    pub fn browser_revision(&self) -> u64 {
        self.browser.revision.load(Ordering::Relaxed)
    }

    pub fn browser_pairings(&self) -> Result<Vec<BrowserPairing>> {
        self.vault()?.browser_pairings()
    }

    pub fn browser_unpair(&self, key: &[u8]) -> Result<()> {
        self.vault()?.browser_unpair(key)?;
        self.browser.known.forget(key)
    }

    /// Whether the vault is open, without waiting: opening through the
    /// extension holds the vault during Argon2, and the window would freeze
    /// with it. `None` means "busy".
    pub fn is_open_now(&self) -> Option<bool> {
        let vault = self.vault.try_lock().ok()?;
        let status = vault.status().ok()?;
        Some(status.initialized && !status.locked)
    }
}
