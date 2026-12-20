//! Importing from Termius: preview and saving.
//!
//! The preview keeps nothing: saving reads again. That way the decrypted
//! passwords are not in memory while the dialog is on screen.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::models::KeychainEntry;
use crate::libs::termius::{self, Existing, Plan, PlannedHost};
use crate::libs::vault::VaultManager;

/// What changes in the vault, in numbers and names. No secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermiusSummary {
    pub hosts: Vec<PlannedHost>,
    pub new_hosts: usize,
    pub new_keys: usize,
    pub new_trusted: usize,
    pub conflicts: usize,
    pub unreadable: usize,
    pub dropped_passwords: usize,
    /// Vault connections that move to the folder they have in Termius.
    pub organized: usize,
    /// Vault connections that gain the user and credential they were missing.
    pub completed: usize,
}

impl TermiusSummary {
    pub fn nothing_new(&self) -> bool {
        self.new_hosts + self.new_keys + self.new_trusted + self.organized + self.completed == 0
    }
}

/// The same as the window's preview, for the AI.
pub(super) fn preview(vault: &Mutex<VaultManager>) -> Result<TermiusSummary> {
    prepare(vault).map(|(_, summary)| summary)
}

/// Imports only if it is still what the user saw.
pub(super) fn import_as_shown(
    vault: &Mutex<VaultManager>,
    shown: &TermiusSummary,
) -> Result<TermiusSummary> {
    let (plan, summary) = prepare(vault)?;
    if summary != *shown {
        return Err(anyhow!("The data changed. Nothing was imported."));
    }
    let mut vault = vault.lock().map_err(|_| anyhow!("Vault unavailable"))?;
    vault.add_all(plan.additions)?;
    Ok(summary)
}

impl Backend {
    /// Is there Termius data on this computer?
    pub fn termius_available(&self) -> bool {
        termius::folder().is_some()
    }

    /// Reads Termius and says what would come in. Runs off the interface.
    pub fn termius_preview(&self, done: impl FnOnce(Result<TermiusSummary>) + Send + 'static) {
        self.termius_run(done, |_, _| Ok(()));
    }

    /// Reads again and saves what is new, all at once.
    pub fn termius_import(&self, done: impl FnOnce(Result<TermiusSummary>) + Send + 'static) {
        let journal = self.journal();
        self.termius_run(done, move |vault, plan| {
            let added = plan.additions.connections.len();
            vault.add_all(std::mem::take(&mut plan.additions))?;
            journal.info(format!("Imported {added} connections from Termius"));
            Ok(())
        });
    }

    fn termius_run(
        &self,
        done: impl FnOnce(Result<TermiusSummary>) + Send + 'static,
        then: impl FnOnce(&mut VaultManager, &mut Plan) -> Result<()> + Send + 'static,
    ) {
        let vault = Arc::clone(&self.vault);
        self.runtime.spawn_blocking(move || {
            let outcome = prepare(&vault).and_then(|(mut plan, summary)| {
                let mut vault = vault.lock().map_err(|_| anyhow!("Vault unavailable"))?;
                then(&mut vault, &mut plan)?;
                Ok(summary)
            });
            done(outcome);
        });
    }
}

fn prepare(vault: &Mutex<VaultManager>) -> Result<(Plan, TermiusSummary)> {
    let folder = termius::folder().ok_or_else(|| anyhow!("Termius was not found here."))?;
    // Before taking the vault: reading the disk must not hold up the interface.
    let found = termius::read(&folder)?;
    let vault = vault.lock().map_err(|_| anyhow!("Vault unavailable"))?;
    let keychain: Vec<KeychainEntry> = vault
        .keychain_list()?
        .iter()
        .map(|entry| vault.keychain_by_id(&entry.id))
        .collect::<Result<_>>()?;
    let connections = vault
        .connections_list()?
        .iter()
        .map(|item| vault.profile_by_id(&item.id))
        .collect::<Result<_>>()?;
    let existing = Existing {
        connections,
        keychain,
        trusted: vault.trusted_hosts()?,
        groups: vault.group_tree()?,
    };
    let plan = termius::plan(found, &existing);
    let summary = TermiusSummary {
        hosts: plan.hosts.clone(),
        new_hosts: plan.additions.connections.len(),
        new_keys: plan.additions.keychain.len(),
        new_trusted: plan.additions.trusted.len(),
        conflicts: plan.conflicts,
        unreadable: plan.unreadable,
        dropped_passwords: plan.dropped_passwords,
        organized: plan.organized,
        completed: plan.completed,
    };
    Ok((plan, summary))
}
