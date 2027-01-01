//! Management of the vaults and the lifecycle of the one that is open.
//!
//! The user can keep several vaults — personal, work, client — and each one
//! is a self-contained directory, with its own master password, mutation log
//! and remote folder. Switching vaults locks the previous one before opening
//! the next: leaving one's key in memory while another is in use would mix
//! contexts that exist precisely to stay separate.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::MutexGuard;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::constants::DEFAULT_VAULT_LABEL;
use crate::libs::models::{SyncTarget, VaultEntry, VaultStatus};
use crate::libs::vault::{VaultManager, VaultRegistry, MIN_MASTER_PASSWORD};

impl Backend {
    /// Registered vaults, in the order they were created.
    pub fn vaults(&self) -> Result<Vec<VaultEntry>> {
        Ok(self.registry()?.list())
    }

    pub fn selected_vault(&self) -> Result<Option<VaultEntry>> {
        Ok(self.registry()?.selected())
    }

    /// Creates a vault and starts pointing at it. The vault is born without a
    /// master password: the opening screen sets it, as on a new device.
    pub fn vault_create(&self, label: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.create(label)?;
            registry.selected_path()?
        };
        self.reopen_vault(path)
    }

    /// Vaults that exist on this user's Drive and are not here yet.
    ///
    /// Without this there was no way for a second device to point at the same
    /// folder: `vault_create` draws a new id, and synchronization turned into
    /// a backup of a single device.
    pub fn remote_vaults(&self) -> Result<Vec<String>> {
        self.remote_vaults_at(SyncTarget::default())
    }

    /// The same, looking at the given destination: it is how a new device
    /// finds a vault that lives on GitHub, before any local vault exists to
    /// keep the choice.
    pub fn remote_vaults_at(&self, target: SyncTarget) -> Result<Vec<String>> {
        let known: std::collections::BTreeSet<String> = self
            .registry()?
            .list()
            .into_iter()
            .map(|entry| entry.id)
            .collect();

        let sync = Arc::clone(&self.sync);
        let found = self.runtime.block_on(async move {
            let mut manager = sync.lock().await;
            manager.use_target(target);
            manager.remote_vaults().await
        })?;

        Ok(found.into_iter().filter(|id| !known.contains(id)).collect())
    }

    /// Joins a vault that already exists on Drive, adopting ITS id.
    ///
    /// The content does not come along: it arrives later, through the log.
    /// Here only the local vault is born, aligned with the remote one.
    pub fn vault_join_remote(&self, id: &str, label: &str, password: &str) -> Result<VaultStatus> {
        self.vault_join_remote_at(SyncTarget::default(), id, label, password)
    }

    /// Joins a vault that lives at the given destination, and stores that
    /// choice in it.
    pub fn vault_join_remote_at(
        &self,
        target: SyncTarget,
        id: &str,
        label: &str,
        password: &str,
    ) -> Result<VaultStatus> {
        let header = {
            let vault_id = id.to_string();
            let sync = Arc::clone(&self.sync);
            let target = target.clone();
            self.runtime
                .block_on(async move {
                    let mut manager = sync.lock().await;
                    manager.use_target(target);
                    manager.probe_remote(&vault_id).await
                })?
                .ok_or_else(|| anyhow!("No vault with that id at the remote destination"))?
        };

        // The password is checked BEFORE anything is created on disk: a wrong
        // password cannot leave a half-created vault in the index.
        if !VaultManager::password_matches_header(id, &header, password)? {
            return Err(anyhow!("Invalid master password for this vault"));
        }

        let path = {
            let mut registry = self.registry()?;
            registry.adopt_remote(id, label)?;
            registry.path_of(id)?
        };

        self.reopen_vault(path)?;
        let mut vault = self.vault()?;
        let status = vault.init_from_remote_header(password, &header)?;
        // The vault is born pointing at where it was found. The content comes
        // from there, so there is nothing to seed.
        if target != SyncTarget::default() {
            vault.set_sync_target(target)?;
            vault.mark_sync_seeded()?;
        }
        Ok(status)
    }

    /// Switches the vault in use. The previous one is locked first: keeping
    /// one vault's key in memory while another is open is a leak between
    /// contexts that should be watertight.
    pub fn vault_select(&self, id: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.select(id)?;
            registry.path_of(id)?
        };
        self.reopen_vault(path)
    }

    pub fn vault_rename(&self, id: &str, label: &str) -> Result<Vec<VaultEntry>> {
        let mut registry = self.registry()?;
        registry.rename(id, label)?;
        Ok(registry.list())
    }

    /// Deletes a vault and everything it holds on this device.
    ///
    /// The content on Drive stays intact: deleting it from here would destroy
    /// the vault for the other devices, and that cannot be a side effect of a
    /// local cleanup.
    pub fn vault_delete(&self, id: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.remove(id)?;
            // Leftover appearance data does not prevent deleting the vault.
            let _ = crate::libs::vault_looks::remove(registry.storage_root(), id);
            if registry.list().is_empty() {
                registry.create(DEFAULT_VAULT_LABEL)?;
            }
            registry.selected_path()?
        };
        self.reopen_vault(path)
    }

    /// Closes the open vault and opens another in its place.
    ///
    /// The AI's connections are cut here, EXPLICITLY. Locking no longer does
    /// it — a locked vault keeps its connections and only refuses what they
    /// ask, so that locking for a minute does not cost the AI its server. But
    /// switching is not locking: the grant that authorised a connection lives
    /// in the vault that is going away, `apps.bin` is per vault, and leaving
    /// an SSH session open to a server belonging to the previous one is not
    /// something the person asked for.
    fn reopen_vault(&self, path: PathBuf) -> Result<VaultStatus> {
        self.agent_cut();
        let mut guard = self
            .vault
            .lock()
            .map_err(|_| anyhow!("Vault unavailable"))?;
        guard.lock();
        *guard = VaultManager::open_at(path)?;
        guard.status()
    }

    pub(super) fn registry(&self) -> Result<MutexGuard<'_, VaultRegistry>> {
        self.registry
            .lock()
            .map_err(|_| anyhow!("Vault index unavailable"))
    }

    /// Records in the index that the selected vault now has a master password.
    fn sync_registry_flag(&self, status: &VaultStatus) {
        let Ok(mut registry) = self.registry() else {
            return;
        };
        let Some(id) = registry.selected_id() else {
            return;
        };
        let _ = registry.mark_initialized(&id, status.initialized);
    }

    pub fn status(&self) -> Result<VaultStatus> {
        self.vault()?.status()
    }

    pub fn initialize(&self, password: &str) -> Result<VaultStatus> {
        let status = self.vault()?.init(password.to_owned())?;
        self.sync_registry_flag(&status);
        Ok(status)
    }

    pub fn unlock(&self, password: &str) -> Result<VaultStatus> {
        let status = self.vault()?.unlock(password.to_owned())?;
        self.browser.reset_failures();
        self.sync_registry_flag(&status);
        Ok(status)
    }

    pub fn lock(&self) -> Result<VaultStatus> {
        // The burst count belongs to an open session. Carrying it across a
        // lock would make the first delivery after unlocking look like the
        // ninth, and ask for a confirmation nobody could explain.
        self.browser.forget_burst();
        Ok(self.vault()?.lock())
    }

    /// Changes the master password. The confirmation is checked before
    /// touching the vault: a mismatch here avoids re-encrypting everything
    /// with a mistyped password, which would lock the user out of their own
    /// data.
    pub fn change_master_password(
        &self,
        current: &str,
        next: &str,
        confirmation: &str,
    ) -> Result<()> {
        if next != confirmation {
            return Err(anyhow!(
                "The new password and the confirmation do not match"
            ));
        }
        if next.chars().count() < MIN_MASTER_PASSWORD {
            return Err(anyhow!(
                "The new password needs at least {} characters",
                MIN_MASTER_PASSWORD
            ));
        }

        let mut vault = self.vault()?;
        vault.verify_master_password(current)?;
        vault.change_master_password(current.to_owned(), next.to_owned())?;
        Ok(())
    }
}
