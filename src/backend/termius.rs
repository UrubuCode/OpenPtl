//! Importar do Termius: prévia e gravação.
//!
//! A prévia não guarda nada: a gravação lê de novo. Assim as senhas abertas não
//! ficam na memória enquanto a caixa está na tela.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::models::KeychainEntry;
use crate::libs::termius::{self, Existing, Plan, PlannedHost};
use crate::libs::vault::VaultManager;

/// O que muda no cofre, em números e nomes. Sem segredo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermiusSummary {
    pub hosts: Vec<PlannedHost>,
    pub new_hosts: usize,
    pub new_keys: usize,
    pub new_trusted: usize,
    pub conflicts: usize,
    pub unreadable: usize,
    pub dropped_passwords: usize,
    /// Conexões do cofre que vão para a pasta que têm no Termius.
    pub organized: usize,
    /// Conexões do cofre que ganham o usuário e a credencial que faltavam.
    pub completed: usize,
}

impl TermiusSummary {
    pub fn nothing_new(&self) -> bool {
        self.new_hosts + self.new_keys + self.new_trusted + self.organized + self.completed == 0
    }
}

/// O mesmo que a prévia da janela, para a IA.
pub(super) fn preview(vault: &Mutex<VaultManager>) -> Result<TermiusSummary> {
    prepare(vault).map(|(_, summary)| summary)
}

/// Importa só se ainda é o que o usuário viu.
pub(super) fn import_as_shown(
    vault: &Mutex<VaultManager>,
    shown: &TermiusSummary,
) -> Result<TermiusSummary> {
    let (plan, summary) = prepare(vault)?;
    if summary != *shown {
        return Err(anyhow!("Os dados mudaram. Nada foi importado."));
    }
    let mut vault = vault.lock().map_err(|_| anyhow!("Cofre indisponível"))?;
    vault.add_all(plan.additions)?;
    Ok(summary)
}

impl Backend {
    /// Há dados do Termius neste computador?
    pub fn termius_available(&self) -> bool {
        termius::folder().is_some()
    }

    /// Lê o Termius e diz o que entraria. Roda fora da interface.
    pub fn termius_preview(&self, done: impl FnOnce(Result<TermiusSummary>) + Send + 'static) {
        self.termius_run(done, |_, _| Ok(()));
    }

    /// Lê de novo e grava o que é novo, de uma vez.
    pub fn termius_import(&self, done: impl FnOnce(Result<TermiusSummary>) + Send + 'static) {
        let journal = self.journal();
        self.termius_run(done, move |vault, plan| {
            let added = plan.additions.connections.len();
            vault.add_all(std::mem::take(&mut plan.additions))?;
            journal.info(format!("Importadas {added} conexões do Termius"));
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
                let mut vault = vault.lock().map_err(|_| anyhow!("Cofre indisponível"))?;
                then(&mut vault, &mut plan)?;
                Ok(summary)
            });
            done(outcome);
        });
    }
}

fn prepare(vault: &Mutex<VaultManager>) -> Result<(Plan, TermiusSummary)> {
    let folder = termius::folder().ok_or_else(|| anyhow!("Não achei o Termius aqui."))?;
    // Antes de pegar o cofre: ler o disco não deve segurar a interface.
    let found = termius::read(&folder)?;
    let vault = vault.lock().map_err(|_| anyhow!("Cofre indisponível"))?;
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
