//! Importing from MobaXterm: preview and saving.
//!
//! The preview keeps nothing: saving reads the file again and refuses if the
//! result is not what the person saw. The format is not validated against real
//! files yet, so what was confirmed must be exactly what is written.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::mobaxterm::{self, Skipped};
use crate::libs::mobaxterm_plan::{self, MobaPlan, PlannedSession};
use crate::libs::vault::VaultManager;

/// What changes in the vault, in numbers and names. No secrets: there are none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobaxtermSummary {
    pub sessions: Vec<PlannedSession>,
    pub skipped: Vec<Skipped>,
    pub new_connections: usize,
    pub new_folders: usize,
    /// Sessions plus skipped lines.
    pub total: usize,
}

impl MobaxtermSummary {
    pub fn nothing_new(&self) -> bool {
        self.new_connections + self.new_folders == 0
    }

    pub fn repeated(&self) -> usize {
        self.sessions.iter().filter(|item| item.repeated).count()
    }
}

impl Backend {
    /// MobaXterm is a Windows product. Elsewhere the import is refused, even
    /// for an exported file, so nobody wonders why a Linux run finds nothing.
    pub fn mobaxterm_supported(&self) -> bool {
        cfg!(windows)
    }

    /// The installed edition's `MobaXterm.ini`, if it is there.
    pub fn mobaxterm_installed_file(&self) -> Option<PathBuf> {
        mobaxterm::candidates().into_iter().next()
    }

    /// Reads the file and says what would come in. Runs off the interface.
    pub fn mobaxterm_preview(
        &self,
        path: PathBuf,
        done: impl FnOnce(Result<MobaxtermSummary>) + Send + 'static,
    ) {
        let vault = Arc::clone(&self.vault);
        self.runtime.spawn_blocking(move || {
            done(prepare(&vault, &path).map(|(_, summary)| summary));
        });
    }

    /// Reads again and saves what is new, only if it is still what was shown.
    pub fn mobaxterm_import(
        &self,
        path: PathBuf,
        shown: MobaxtermSummary,
        done: impl FnOnce(Result<MobaxtermSummary>) + Send + 'static,
    ) {
        let vault = Arc::clone(&self.vault);
        let journal = self.journal();
        self.runtime.spawn_blocking(move || {
            let outcome = prepare(&vault, &path).and_then(|(plan, summary)| {
                if summary != shown {
                    return Err(anyhow!("The data changed. Nothing was imported."));
                }
                let mut vault = vault.lock().map_err(|_| anyhow!("Vault unavailable"))?;
                vault.add_all(plan.additions)?;
                journal.info(format!(
                    "Imported {} connections from MobaXterm",
                    summary.new_connections
                ));
                Ok(summary)
            });
            done(outcome);
        });
    }
}

fn prepare(vault: &Mutex<VaultManager>, path: &Path) -> Result<(MobaPlan, MobaxtermSummary)> {
    if !cfg!(windows) {
        return Err(anyhow!(crate::lang::tr(
            "Importing from MobaXterm only works on Windows."
        )));
    }
    // Before taking the vault: reading the disk must not hold up the interface.
    let found = mobaxterm::read(path)?;
    let vault = vault.lock().map_err(|_| anyhow!("Vault unavailable"))?;
    let connections = vault.connections_list()?;
    let plan = mobaxterm_plan::plan(found, &connections, &vault.group_tree()?);
    let summary = MobaxtermSummary {
        sessions: plan.sessions.clone(),
        skipped: plan.skipped.clone(),
        new_connections: plan.additions.connections.len(),
        new_folders: plan.new_folders,
        total: plan.total,
    };
    Ok((plan, summary))
}
