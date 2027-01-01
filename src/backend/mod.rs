//! The single facade the UI uses to reach the domain.
//!
//! The presentation layer never touches `VaultManager`, files or tokio
//! directly: it turns user actions into calls on this module and gets back
//! only domain models.
#![allow(dead_code)]

mod agent;
mod api;
mod apps;
mod autosync;
mod browser;
mod browser_import;
pub use browser_import::{ImportOutcome, ImportPlan};
mod connecting;
mod external_edit;
pub use external_edit::{finish_all as finish_external_edits, sweep_stale as sweep_external_edits};
mod forwarding;
mod groups;
mod idle;
mod ledger;
mod local_channel;
mod monitor;
mod monitor_gauge;
mod session_keys;
mod session_pointer;
pub use session_pointer::{MouseGesture, SearchCommand};
mod mobaxterm;
mod session_state;
mod session_view;
pub mod sessions;
mod sftp;
mod sftp_drop;
mod sftp_ops;
mod sftp_replace;
pub(crate) mod sftp_stage;
mod sftp_text;
mod sftp_tree;
pub(crate) use sftp_drop::drop_name;
pub use sftp_text::EDITOR_MAX_BYTES;
pub use sftp_tree::{Outcome as UploadOutcome, Progress as UploadProgress};
mod site_logins;
mod sync;
mod termius;
mod update;
mod vault_looks;
mod vaults;
mod workspace_save;

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use tokio::runtime::Runtime;
use tokio::sync::Mutex as AsyncMutex;
use zeroize::Zeroizing;

use crate::constants::DEFAULT_VAULT_LABEL;
use crate::libs::cancel::CancelToken;
use crate::libs::instance_lock::InstanceLock;
use crate::libs::journal::Journal;
use crate::libs::known_hosts::known_hosts_list;
use crate::libs::models::{
    AppSettings, AuthServer, ConnectionOptions, ConnectionProfile, KeychainEntry, KnownHostEntry,
    Note,
};
use crate::libs::ssh::certificate;
use crate::libs::ssh::keygen::{self, GeneratedKey, KeyAlgorithm};
use crate::libs::sync::{Reporter as SyncReporter, SyncManager};
use crate::libs::vault::{VaultManager, VaultRegistry};

#[allow(unused_imports)]
pub use crate::libs::ssh::forward::TunnelStatus;
pub use agent::{
    visible_command, AgentAnswer, AgentEvent, AgentQuestion, QuestionKind, TypedCredential,
};
pub use connecting::ConnectView;
pub use monitor::{format_uptime, GaugeView};

pub use mobaxterm::MobaxtermSummary;
pub use termius::TermiusSummary;

pub struct Backend {
    registry: Arc<Mutex<VaultRegistry>>,
    vault: Arc<Mutex<VaultManager>>,
    runtime: Runtime,
    sync: Arc<AsyncMutex<SyncManager>>,
    sync_reporter: SyncReporter,
    /// Cancels the OAuth login in flight. It sits outside the `SyncManager`
    /// mutex because the login holds that until the browser answers.
    login_cancel: Arc<Mutex<CancelToken>>,
    journal: Journal,
    /// Releasing the lock on shutdown is left to `Drop`.
    #[allow(dead_code)]
    instance_lock: InstanceLock,
    /// Notified when terminal output arrives. The interface layer sets it,
    /// since it knows how to come back through Slint's event loop -- the
    /// backend does not know Slint, and no rule in CLAUDE.md allows it to.
    redraw: sessions::Redraw,
    /// Open SSH sessions, by id.
    sessions: sessions::SharedSessions,
    idle: Arc<idle::IdleClock>,
    browser: Arc<browser::BrowserLink>,
    agent: Arc<agent::AgentLink>,
    auto_sync: autosync::AutoSync,
    /// The live strip of each session that has one turned on.
    monitors: monitor::Monitors,
}

impl Backend {
    /// Event journal, shared with the interface.
    pub fn journal(&self) -> Journal {
        self.journal.clone()
    }

    pub fn new() -> Result<Self> {
        let mut registry = VaultRegistry::new()?;

        // One instance per machine. Two processes read and rewrote the same
        // mutation journal: each applied its mutation over the state it had
        // read, and the second to write erased the first one's batch, which
        // never went up to Drive. Atomic writing prevents a half-written file,
        // not a lost update.
        let instance_lock = InstanceLock::acquire(registry.storage_root())?;
        // There is always a selected vault. An empty index only happens on the
        // first run; creating the default vault here leaves the opening screen
        // with the same flow as ever, asking for the master password.
        if registry.list().is_empty() {
            registry.create(DEFAULT_VAULT_LABEL)?;
        }
        let vault = VaultManager::open_at(registry.selected_path()?)?;
        let storage_root = registry.storage_root().to_path_buf();
        let vault = Arc::new(Mutex::new(vault));
        let journal = Journal::new();
        let idle = Arc::new(idle::IdleClock::new());
        let browser = Arc::new(browser::BrowserLink::new(
            Arc::clone(&vault),
            Arc::clone(&idle),
            journal.clone(),
            &storage_root,
        ));

        let agent = Arc::new(agent::AgentLink::new(Arc::clone(&vault), journal.clone()));

        let backend = Self {
            registry: Arc::new(Mutex::new(registry)),
            vault,
            runtime: Runtime::new()?,
            sync: Arc::new(AsyncMutex::new(SyncManager::new())),
            sync_reporter: SyncReporter::new(),
            login_cancel: Arc::new(Mutex::new(CancelToken::new())),
            journal,
            instance_lock,
            redraw: Default::default(),
            sessions: Default::default(),
            idle,
            browser,
            agent,
            auto_sync: autosync::AutoSync::default(),
            monitors: Default::default(),
        };
        // Neither exists on a phone: each application is sealed in its own
        // sandbox, so no browser and no AI could reach the channel. A door
        // nobody can knock on is only a door.
        if !cfg!(target_os = "android") {
            // Development only until the installer carries the bridge: a
            // published build does not open a channel nobody uses.
            if cfg!(debug_assertions) {
                backend.serve_browser(&storage_root);
            }
            // Always: the key that turns on AI use is in the vault, and a
            // locked vault cannot be read. When off, the channel only
            // answers that.
            backend.serve_agent(&storage_root);
        }
        backend.watch_lock_for_tunnels();
        backend.watch_lock_for_screens();
        backend.watch_sessions_for_monitor();
        Ok(backend)
    }

    pub fn connections(&self) -> Result<Vec<ConnectionProfile>> {
        self.vault()?.connections_list()
    }

    pub fn connection(&self, id: &str) -> Result<ConnectionProfile> {
        self.vault()?.profile_by_id(id)
    }

    pub fn connection_save(&self, profile: ConnectionProfile) -> Result<ConnectionProfile> {
        self.vault()?.connection_save(profile)
    }

    /// Everything about a connection that is not its address.
    pub fn connection_options(&self, id: &str) -> Result<ConnectionOptions> {
        self.vault()?.connection_options(id)
    }

    pub fn connection_options_save(&self, options: ConnectionOptions) -> Result<()> {
        let saved = self.vault()?.connection_options_save(options);
        // The session monitor reads this file. Telling it now is what lets the
        // scan stop polling the vault for a setting that only changes here.
        self.monitors.recheck();
        saved
    }

    pub fn connection_delete(&self, id: &str) -> Result<()> {
        self.vault()?.connection_delete(id)
    }

    pub fn settings(&self) -> Result<AppSettings> {
        self.vault()?.settings_get()
    }

    pub fn settings_update(&self, settings: AppSettings) -> Result<AppSettings> {
        self.vault()?.settings_update(settings)
    }

    pub fn keychain(&self) -> Result<Vec<KeychainEntry>> {
        self.vault()?.keychain_list()
    }

    pub fn keychain_entry(&self, id: &str) -> Result<KeychainEntry> {
        self.vault()?.keychain_by_id(id)
    }

    pub fn keychain_save(&self, entry: KeychainEntry) -> Result<KeychainEntry> {
        if let Some(public) = entry.public_key.as_deref() {
            let private = entry.private_key.as_ref().map(|key| key.expose());
            certificate::check(public, private, entry.passphrase.as_deref())?;
        }
        self.vault()?.keychain_save(entry)
    }

    pub fn keychain_delete(&self, id: &str) -> Result<()> {
        self.vault()?.keychain_delete(id)
    }

    /// Generates a key pair OFF the interface thread.
    ///
    /// Generating RSA 4096 costs seconds of CPU. Done inside the Slint
    /// callback, it freezes the whole window — no repainting, no response to
    /// the mouse — and the operating system ends up marking the program as
    /// "not responding". The user concludes it hung, and technically they
    /// are right.
    ///
    /// It does not touch the vault: the key goes back to the form and is only
    /// stored if the person clicks Save.
    pub fn keychain_generate_key<F>(
        &self,
        algorithm: KeyAlgorithm,
        comment: String,
        passphrase: String,
        on_done: F,
    ) where
        F: FnOnce(Result<GeneratedKey>) + Send + 'static,
    {
        let passphrase = Zeroizing::new(passphrase);
        self.runtime.spawn_blocking(move || {
            on_done(keygen::generate(
                algorithm,
                &comment,
                Some(passphrase.as_str()),
            ))
        });
    }

    pub fn notes(&self) -> Result<Vec<Note>> {
        self.vault()?.notes_list()
    }

    pub fn note(&self, id: &str) -> Result<Note> {
        self.notes()?
            .into_iter()
            .find(|note| note.id == id)
            .ok_or_else(|| anyhow!("Note not found"))
    }

    pub fn note_save(&self, note: Note) -> Result<Note> {
        self.vault()?.note_save(note)
    }

    pub fn note_delete(&self, id: &str) -> Result<()> {
        self.vault()?.note_delete(id)
    }

    pub fn storage_path(&self) -> Result<String> {
        Ok(self.vault()?.storage_path().to_string_lossy().to_string())
    }

    pub fn known_hosts(&self) -> Result<Vec<KnownHostEntry>> {
        let path = self.vault()?.known_hosts_path();
        known_hosts_list(Some(&path.to_string_lossy()))
    }

    /// Removes a host and returns the file to protected storage, so that the
    /// revocation survives the next unlock.
    /// Revokes a trusted host.
    ///
    /// It no longer edits the working file to recapture afterwards: capture
    /// became additive only, so removing from there would not remove from the
    /// vault. Removal is a vault operation, which regenerates the file.
    pub fn known_host_remove(&self, line_raw: &str) -> Result<()> {
        self.vault()?.revoke_known_host(line_raw)
    }

    /// Available authentication servers.
    pub fn auth_servers(&self) -> Result<Vec<AuthServer>> {
        self.vault()?.auth_servers_list()
    }

    pub fn selected_auth_server(&self) -> Result<AuthServer> {
        self.vault()?.selected_auth_server()
    }

    /// Chooses which server authentication goes through.
    pub fn select_auth_server(&self, id: &str) -> Result<()> {
        let mut settings = self.settings()?;
        settings.selected_auth_server_id = Some(id.to_owned());
        self.settings_update(settings)?;
        Ok(())
    }

    /// Recaptures the working known_hosts into protected storage.
    /// It has to run after any acceptance of a new host.
    pub fn capture_known_hosts(&self) -> Result<()> {
        self.vault()?.capture_known_hosts()
    }

    fn vault(&self) -> Result<MutexGuard<'_, VaultManager>> {
        self.vault
            .lock()
            .map_err(|_| anyhow!("Vault state became inconsistent"))
    }
}
