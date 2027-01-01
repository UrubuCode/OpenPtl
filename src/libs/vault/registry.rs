//! Index of the local vaults.
//!
//! Each vault is a complete directory at `OpenPtl/vaults/<id>`, with its own
//! `openptl.bin`, mutation log and remote folder. Separating by directory — and
//! not by file prefix — is what will allow adding vaults of remote
//! origin later, since a whole vault becomes a movable unit.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::Utc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use directories::ProjectDirs;

use super::helpers::ensure_uuid;
use super::storage::{is_bin_file_name, read_bin_file, write_bin_file};
use crate::constants::{
    CURRENT_PAYLOAD_VERSION, CURRENT_STORAGE_VERSION, DEFAULT_VAULT_LABEL, LEGACY_PROFILE_DIR_NAME,
    LEGACY_VAULT_FILE_NAME, OPENPTL_FILE_NAME, STORAGE_DIR_NAME, VAULTS_DIR_NAME,
    VAULTS_REGISTRY_FILE_NAME, VAULT_LABEL_MAX_LEN,
};
use crate::libs::models::{VaultEntry, VaultsBinPayload};

pub struct VaultRegistry {
    storage_root: PathBuf,
    vaults_root: PathBuf,
    registry_path: PathBuf,
    payload: VaultsBinPayload,
}

/// The data directory, on a phone. Set once, at startup.
///
/// There is no system default to resolve there: `directories` answers a
/// desktop-shaped path, and the real one is the per-app sandbox that only the
/// platform knows — `AndroidApp::internal_data_path` hands it over when the
/// activity starts. Same shape as `secret_store::init_dir`, which had to
/// solve this first.
#[cfg(any(target_os = "android", target_os = "ios"))]
static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Says where the data lives. Call before anything opens a vault.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn init_dir(dir: PathBuf) {
    let _ = DATA_DIR.set(dir);
}

impl VaultRegistry {
    /// The directory the platform gave at startup.
    ///
    /// Fails loudly rather than guessing: a vault written to the wrong
    /// directory is a vault the person cannot find again, and on a phone an
    /// unwritable guess would look like an empty installation.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    pub fn new() -> Result<Self> {
        let dir = DATA_DIR
            .get()
            .ok_or_else(|| anyhow!("The data directory was not set before opening the vault"))?;
        Self::new_in(dir.clone())
    }

    /// Resolves the data directory by the system default.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn new() -> Result<Self> {
        // To rehearse with a disposable vault.
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
            return Self::new_in(PathBuf::from(dir));
        }
        let dirs = ProjectDirs::from("com", "urubucode", "openptl")
            .ok_or_else(|| anyhow!("Could not resolve the application data directory"))?;
        Self::new_in(dirs.data_dir().to_path_buf())
    }

    pub fn new_in(data_dir: PathBuf) -> Result<Self> {
        let storage_root = data_dir.join(STORAGE_DIR_NAME);
        let vaults_root = storage_root.join(VAULTS_DIR_NAME);
        fs::create_dir_all(&vaults_root)
            .with_context(|| format!("Failed to create directory {}", vaults_root.display()))?;

        let registry_path = storage_root.join(VAULTS_REGISTRY_FILE_NAME);
        let payload = if registry_path.exists() {
            read_bin_file(&registry_path).unwrap_or_default()
        } else {
            VaultsBinPayload::default()
        };

        let mut registry = Self {
            storage_root,
            vaults_root,
            registry_path,
            payload,
        };

        registry.purge_legacy_artifacts();
        registry.adopt_single_vault_layout()?;
        registry.forget_missing()?;
        registry.drop_outdated_vaults()?;
        registry.ensure_selection()?;
        Ok(registry)
    }

    /// Deletes leftovers from earlier installations that no current version reads.
    ///
    /// They are the `vault.enc.json` from the Tauri days and the `default` folder of the layout
    /// that preceded vaults by directory. Failing here does not interrupt
    /// opening: it is cleanup, not a prerequisite.
    fn purge_legacy_artifacts(&self) {
        if let Some(data_dir) = self.storage_root.parent() {
            let _ = fs::remove_file(data_dir.join(LEGACY_VAULT_FILE_NAME));
        }

        let legacy_default = self.storage_root.join(LEGACY_PROFILE_DIR_NAME);
        if legacy_default.is_dir() {
            let _ = fs::remove_dir_all(&legacy_default);
        }
    }

    /// Takes out of the index the vaults this version does not know how to open.
    ///
    /// The directory is MOVED aside, not deleted. The version sits in a plaintext field
    /// with no MAC in `openptl.bin`: deleting on its word meant a corrupted byte
    /// — or one tampered with from outside — destroyed the whole vault.
    fn drop_outdated_vaults(&mut self) -> Result<()> {
        let outdated: Vec<String> = self
            .payload
            .vaults
            .iter()
            .filter(|entry| is_outdated_vault(&self.vaults_root.join(&entry.id)))
            .map(|entry| entry.id.clone())
            .collect();

        if outdated.is_empty() {
            return Ok(());
        }

        for id in &outdated {
            let _ = set_aside_vault(&self.vaults_root.join(id));
        }
        self.payload
            .vaults
            .retain(|entry| !outdated.contains(&entry.id));
        self.persist()
    }

    /// Moves a single-vault installation into `vaults/<id>`.
    ///
    /// Without this the user would lose the vault on updating: the files loose in the
    /// root would stop being found and would look like a nonexistent vault.
    fn adopt_single_vault_layout(&mut self) -> Result<()> {
        if !self.storage_root.join(OPENPTL_FILE_NAME).exists() {
            return Ok(());
        }

        // Single vault written in the previous format: adopting it would only postpone the error
        // to the password screen, which would have no way to open it.
        if is_outdated_vault(&self.storage_root) {
            return self.discard_single_vault_layout();
        }

        let entry = self.new_entry(DEFAULT_VAULT_LABEL);
        let target = self.vaults_root.join(&entry.id);
        fs::create_dir_all(&target)
            .with_context(|| format!("Failed to create directory {}", target.display()))?;

        for item in fs::read_dir(&self.storage_root)
            .with_context(|| format!("Failed to list {}", self.storage_root.display()))?
        {
            let path = item?.path();
            if path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name() else {
                continue;
            };
            // Only the vault's files. The clear `known_hosts` is regenerated on
            // unlock, and leftovers of the old installer do not travel along.
            if name == VAULTS_REGISTRY_FILE_NAME || !is_bin_file_name(&name.to_string_lossy()) {
                continue;
            }
            fs::rename(&path, target.join(name))
                .with_context(|| format!("Failed to move {}", path.display()))?;
        }

        let mut adopted = entry;
        adopted.initialized = true;
        self.payload.selected = Some(adopted.id.clone());
        self.payload.vaults.push(adopted);
        self.persist()
    }

    /// Deletes the loose files at the root of the old single vault.
    /// Gets a single vault this version does not open out of the way.
    ///
    /// The files are MOVED to `incompativel-<epoch>/`, not deleted. The
    /// decision comes from `is_outdated_vault`, which reads the `version` field of
    /// `openptl.bin` — plaintext with no MAC. Deleting on its basis meant
    /// that a corrupted byte, or one tampered with from outside, destroyed the whole vault.
    /// It is the same rule `drop_outdated_vaults` already followed; this path had
    /// been left behind.
    fn discard_single_vault_layout(&self) -> Result<()> {
        let target = self
            .storage_root
            .join(format!("incompativel-{}", Utc::now().timestamp()));

        for item in fs::read_dir(&self.storage_root)
            .with_context(|| format!("Failed to list {}", self.storage_root.display()))?
        {
            let path = item?.path();
            if path.is_dir() {
                continue;
            }
            let Some(name) = path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
            else {
                continue;
            };
            if name == VAULTS_REGISTRY_FILE_NAME {
                continue;
            }

            fs::create_dir_all(&target)
                .with_context(|| format!("Failed to create {}", target.display()))?;
            fs::rename(&path, target.join(&name))
                .with_context(|| format!("Failed to move {}", path.display()))?;
        }
        Ok(())
    }

    /// Drops from the index vaults whose directory vanished — deleted by hand, for
    /// example. Keeping them would make the interface offer a vault that does not open.
    fn forget_missing(&mut self) -> Result<()> {
        let vaults_root = self.vaults_root.clone();
        let before = self.payload.vaults.len();
        self.payload
            .vaults
            .retain(|entry| vaults_root.join(&entry.id).is_dir());

        if self.payload.vaults.len() == before {
            return Ok(());
        }
        self.persist()
    }

    fn ensure_selection(&mut self) -> Result<()> {
        let valid = self
            .payload
            .selected
            .as_ref()
            .map(|id| self.payload.vaults.iter().any(|entry| &entry.id == id))
            .unwrap_or(false);
        if valid {
            return Ok(());
        }

        self.payload.selected = self.payload.vaults.first().map(|entry| entry.id.clone());
        self.persist()
    }

    fn new_entry(&self, label: &str) -> VaultEntry {
        VaultEntry {
            // v7 so that the listing comes out in creation order without keeping
            // a separate index.
            id: uuid::Uuid::now_v7().to_string(),
            label: normalize_label(label),
            created_at: Utc::now().timestamp(),
            initialized: false,
        }
    }

    pub fn list(&self) -> Vec<VaultEntry> {
        self.payload.vaults.clone()
    }

    pub fn selected_id(&self) -> Option<String> {
        self.payload.selected.clone()
    }

    pub fn selected(&self) -> Option<VaultEntry> {
        let id = self.payload.selected.as_ref()?;
        self.payload
            .vaults
            .iter()
            .find(|entry| &entry.id == id)
            .cloned()
    }

    /// Directory of the selected vault, created if it does not exist yet.
    pub fn selected_path(&self) -> Result<PathBuf> {
        let id = self
            .selected_id()
            .ok_or_else(|| anyhow!("No vault selected"))?;
        self.path_of(&id)
    }

    pub fn path_of(&self, id: &str) -> Result<PathBuf> {
        let entry = self
            .payload
            .vaults
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| anyhow!("Vault {} not found", id))?;
        let path = self.vaults_root.join(&entry.id);
        fs::create_dir_all(&path)
            .with_context(|| format!("Failed to create directory {}", path.display()))?;
        Ok(path)
    }

    /// Adopts a vault that already exists on Drive, with ITS id.
    ///
    /// `create` draws a new id, so a second device never pointed
    /// to the same remote folder: in practice synchronization was a one-device
    /// backup. The id is the name of the local directory and of the remote folder, and is
    /// what keeps the two sides aligned.
    pub fn adopt_remote(&mut self, id: &str, label: &str) -> Result<VaultEntry> {
        ensure_uuid(id, "vault")?;
        if self.payload.vaults.iter().any(|entry| entry.id == id) {
            return Err(anyhow!("This vault is already on this device"));
        }

        let label = self.unique_label(label);
        let entry = VaultEntry {
            id: id.to_string(),
            label,
            created_at: Utc::now().timestamp(),
            // Not yet: only after `init_from_remote_header` opens with the
            // master password.
            initialized: false,
        };

        fs::create_dir_all(self.vaults_root.join(&entry.id))
            .with_context(|| format!("Failed to create vault directory {}", entry.id))?;

        self.payload.selected = Some(entry.id.clone());
        self.payload.vaults.push(entry.clone());
        self.persist()?;
        Ok(entry)
    }

    /// Free label: the remote vault's may collide with a local one.
    fn unique_label(&self, label: &str) -> String {
        let base = normalize_label(label);
        let base = if base.is_empty() {
            DEFAULT_VAULT_LABEL.to_string()
        } else {
            base
        };

        let mut candidate = base.clone();
        let mut suffix = 2;
        while self
            .payload
            .vaults
            .iter()
            .any(|entry| entry.label.eq_ignore_ascii_case(&candidate))
        {
            candidate = normalize_label(&format!("{base} ({suffix})"));
            suffix += 1;
        }
        candidate
    }

    pub fn create(&mut self, label: &str) -> Result<VaultEntry> {
        let label = normalize_label(label);
        if label.is_empty() {
            return Err(anyhow!("Enter a name for the vault"));
        }
        if self
            .payload
            .vaults
            .iter()
            .any(|entry| entry.label.eq_ignore_ascii_case(&label))
        {
            return Err(anyhow!("A vault with that name already exists"));
        }

        let entry = self.new_entry(&label);
        fs::create_dir_all(self.vaults_root.join(&entry.id))
            .with_context(|| format!("Failed to create vault directory {}", entry.id))?;

        self.payload.selected = Some(entry.id.clone());
        self.payload.vaults.push(entry.clone());
        self.persist()?;
        Ok(entry)
    }

    pub fn select(&mut self, id: &str) -> Result<VaultEntry> {
        let entry = self
            .payload
            .vaults
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("Vault {} not found", id))?;

        self.payload.selected = Some(entry.id.clone());
        self.persist()?;
        Ok(entry)
    }

    pub fn rename(&mut self, id: &str, label: &str) -> Result<VaultEntry> {
        let label = normalize_label(label);
        if label.is_empty() {
            return Err(anyhow!("Enter a name for the vault"));
        }
        if self
            .payload
            .vaults
            .iter()
            .any(|entry| entry.id != id && entry.label.eq_ignore_ascii_case(&label))
        {
            return Err(anyhow!("A vault with that name already exists"));
        }

        let entry = self
            .payload
            .vaults
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or_else(|| anyhow!("Vault {} not found", id))?;
        entry.label = label;
        let updated = entry.clone();
        self.persist()?;
        Ok(updated)
    }

    /// Marks that the vault now has a master password.
    pub fn mark_initialized(&mut self, id: &str, initialized: bool) -> Result<()> {
        let Some(entry) = self.payload.vaults.iter_mut().find(|item| item.id == id) else {
            return Ok(());
        };
        if entry.initialized == initialized {
            return Ok(());
        }
        entry.initialized = initialized;
        self.persist()
    }

    /// Deletes the vault and all its content on disk.
    ///
    /// The remote content is not touched: deleting the Drive folder from one
    /// device would destroy the vault for all the others, and that is a decision
    /// that needs a gesture of its own.
    pub fn remove(&mut self, id: &str) -> Result<()> {
        if !self.payload.vaults.iter().any(|entry| entry.id == id) {
            return Err(anyhow!("Vault {} not found", id));
        }

        let path = self.vaults_root.join(id);
        if path.is_dir() {
            fs::remove_dir_all(&path)
                .with_context(|| format!("Failed to remove {}", path.display()))?;
        }

        self.payload.vaults.retain(|entry| entry.id != id);
        self.ensure_selection()?;
        self.persist()
    }

    fn persist(&self) -> Result<()> {
        let payload = VaultsBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            selected: self.payload.selected.clone(),
            vaults: self.payload.vaults.clone(),
        };
        write_bin_file(&self.registry_path, &payload)
    }

    pub fn storage_root(&self) -> &Path {
        &self.storage_root
    }
}

/// Does a directory hold a vault of an earlier format?
///
/// A vault still without `openptl.bin` is new, not old. The version only counts as
/// old when it can be read and is lower than the current one.
/// A vault written in a format earlier than this version's.
///
/// An unreadable header does NOT count: that is the case of an old installation that single-vault
/// adoption handles. A greater version does not either: it is the vault of a later
/// build, and touching it would destroy valid user data.
fn is_outdated_vault(dir: &Path) -> bool {
    let path = dir.join(OPENPTL_FILE_NAME);
    if !path.exists() {
        return false;
    }

    read_bin_file::<super::OpenPtlBin>(&path)
        .map(|file| file.version < CURRENT_STORAGE_VERSION)
        .unwrap_or(false)
}

/// Moves an incompatible vault to `<id>.incompativel-<epoch>`.
///
/// It preserves the content instead of destroying it: the decision to delete is the user's,
/// not that of an unauthenticated field.
fn set_aside_vault(dir: &Path) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let stamp = Utc::now().timestamp();
    let name = dir
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "cofre".to_string());
    let target = dir.with_file_name(format!("{}.incompativel-{}", name, stamp));
    fs::rename(dir, &target)
        .with_context(|| format!("Failed to move incompatible vault to {}", target.display()))
}

fn normalize_label(input: &str) -> String {
    input.trim().chars().take(VAULT_LABEL_MAX_LEN).collect()
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
