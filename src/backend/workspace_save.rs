//! Saved workspaces on the facade. Local to this device (step 5a).
//!
//! Nothing here logs: a path is data about the user's servers.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use chrono::Utc;

use super::Backend;
use crate::libs::workspace_save::{Restored, SavedEntry, SavedWorkspace};

impl Backend {
    /// Every saved workspace, unreadable ones included, so the list can show
    /// them instead of losing them.
    pub fn workspace_saves(&self) -> Result<Vec<SavedEntry>> {
        Ok(self.vault()?.workspace_saves()?.entries())
    }

    /// Saves, replacing the record with the same id. An empty id makes a new
    /// one. The workspace is validated before anything is written.
    pub fn workspace_save(&self, mut saved: SavedWorkspace) -> Result<SavedWorkspace> {
        if saved.id.trim().is_empty() {
            saved.id = uuid::Uuid::new_v4().to_string();
        }
        saved.saved_at = Utc::now().timestamp();
        let mut vault = self.vault()?;
        let mut file = vault.workspace_saves()?;
        file.upsert(&saved)?;
        vault.workspace_saves_write(&file)?;
        Ok(saved)
    }

    pub fn workspace_save_rename(&self, id: &str, name: &str) -> Result<()> {
        let mut vault = self.vault()?;
        let mut file = vault.workspace_saves()?;
        let mut saved = file
            .get(id)
            .ok_or_else(|| anyhow!("Saved workspace not found"))??;
        saved.name = name.trim().to_string();
        file.upsert(&saved)?;
        vault.workspace_saves_write(&file)
    }

    pub fn workspace_save_delete(&self, id: &str) -> Result<()> {
        let mut vault = self.vault()?;
        let mut file = vault.workspace_saves()?;
        if file.remove(id) {
            vault.workspace_saves_write(&file)?;
        }
        Ok(())
    }

    /// Prepares a saved workspace to open in an area of `width` x `height`.
    /// Connection ids are resolved against the vault here; nothing connects.
    /// A missing connection or a small screen never refuses (see
    /// [`Restored`]); only a record that fails validation does.
    pub fn workspace_save_open(&self, id: &str, width: i32, height: i32) -> Result<Restored> {
        let vault = self.vault()?;
        let saved = vault
            .workspace_saves()?
            .get(id)
            .ok_or_else(|| anyhow!("Saved workspace not found"))??;
        let known: HashSet<String> = vault
            .connections_list()?
            .into_iter()
            .map(|c| c.id)
            .collect();
        saved.restore(&known, width, height)
    }
}
