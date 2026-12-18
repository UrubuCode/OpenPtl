//! Desbloqueio do cofre por Ledger.
//!
//! O aparelho espera o dono confirmar por até dois minutos. Por isso cada
//! operação roda numa thread de bloqueio do runtime e em três tempos: pega o
//! desafio com o cofre travado por um instante, fala com o Ledger SEM segurar
//! o cofre, e só então volta a ele com a assinatura. Segurar o cofre durante a
//! espera pararia o relógio de inatividade e todo o resto da interface.
//!
//! A assinatura nunca sai daqui: vive em `Zeroizing` entre o aparelho e o
//! cofre, e nenhuma mensagem de erro a carrega.

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

use super::Backend;
use crate::libs::ledger::{self, Transport};
use crate::libs::models::VaultStatus;
use crate::libs::vault::{LedgerInfo, VaultManager};

/// O que a interface precisa saber para oferecer o Ledger.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerAvailability {
    /// Há transporte nesta plataforma. No celular é sempre falso.
    pub supported: bool,
    /// O cofre selecionado tem `ledger.bin`.
    pub enabled: bool,
    /// Endereço da carteira que abre o cofre, para o dono reconhecê-la.
    pub address: String,
}

impl Backend {
    pub fn ledger_availability(&self) -> LedgerAvailability {
        let info = self
            .vault()
            .and_then(|vault| vault.ledger_info())
            .unwrap_or_default();
        LedgerAvailability {
            supported: ledger::transport_available(),
            enabled: info.is_some(),
            address: info.map(|info| info.address).unwrap_or_default(),
        }
    }

    /// Abre o cofre selecionado com o Ledger conectado.
    pub fn ledger_unlock<F>(&self, on_done: F)
    where
        F: FnOnce(Result<VaultStatus>) + Send + 'static,
    {
        let vault = Arc::clone(&self.vault);
        self.runtime
            .spawn_blocking(move || on_done(unlock(&vault, ledger::open_transport)));
    }

    /// Ativa o Ledger no cofre aberto. A senha mestre é conferida antes de o
    /// aparelho ser chamado.
    pub fn ledger_enable<F>(&self, password: String, on_done: F)
    where
        F: FnOnce(Result<LedgerInfo>) + Send + 'static,
    {
        let password = Zeroizing::new(password);
        let vault = Arc::clone(&self.vault);
        self.runtime
            .spawn_blocking(move || on_done(enable(&vault, &password, ledger::open_transport)));
    }

    /// Apaga o `ledger.bin`. A senha continua abrindo o cofre.
    pub fn ledger_disable<F>(&self, on_done: F)
    where
        F: FnOnce(Result<()>) + Send + 'static,
    {
        let vault = Arc::clone(&self.vault);
        self.runtime
            .spawn_blocking(move || on_done(locked(&vault).and_then(|mut v| v.ledger_disable())));
    }
}

type Opened = Result<Box<dyn Transport>>;

pub(super) fn unlock(
    vault: &Mutex<VaultManager>,
    open: impl FnOnce() -> Opened,
) -> Result<VaultStatus> {
    let challenge = locked(vault)?.ledger_challenge()?;

    let mut transport = open()?;
    let signature =
        ledger::sign_personal_message(transport.as_mut(), &challenge.path, &challenge.message)?;
    drop(transport);

    locked(vault)?.unlock_with_ledger(&challenge, &signature)
}

fn enable(
    vault: &Mutex<VaultManager>,
    password: &str,
    open: impl FnOnce() -> Opened,
) -> Result<LedgerInfo> {
    if !ledger::transport_available() {
        return Err(anyhow!("Ledger indisponível nesta plataforma"));
    }
    let challenge = locked(vault)?.ledger_begin_enable(password)?;

    let mut transport = open()?;
    let address = ledger::address(transport.as_mut(), &challenge.path)?;
    // Duas vezes, como o `chaves` faz: se o aparelho não assinar sempre igual,
    // a assinatura não serve de chave, e é melhor saber agora do que na hora
    // de abrir o cofre.
    let first =
        ledger::sign_personal_message(transport.as_mut(), &challenge.path, &challenge.message)?;
    let second =
        ledger::sign_personal_message(transport.as_mut(), &challenge.path, &challenge.message)?;
    drop(transport);
    if *first != *second {
        return Err(anyhow!(
            "O Ledger deu assinaturas diferentes; não é seguro usá-lo como chave"
        ));
    }

    locked(vault)?.ledger_enable(&challenge, &address, &first)
}

fn locked(vault: &Mutex<VaultManager>) -> Result<MutexGuard<'_, VaultManager>> {
    vault
        .lock()
        .map_err(|_| anyhow!("Estado do cofre ficou inconsistente"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::ledger::fake::{FakeLedger, FAKE_ADDRESS};

    const PASSWORD: &str = "senha-mestre-longa";

    fn vault_in(dir: &tempfile::TempDir) -> Mutex<VaultManager> {
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("abrir");
        vault.init(PASSWORD.to_string()).expect("init");
        Mutex::new(vault)
    }

    fn fake(seed: u8) -> impl FnOnce() -> Opened {
        move || Ok(Box::new(FakeLedger::new(seed)) as Box<dyn Transport>)
    }

    #[test]
    fn enables_unlocks_and_keeps_the_password_working() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir);

        let info = enable(&vault, PASSWORD, fake(9)).expect("ativar");
        assert_eq!(info.address, FAKE_ADDRESS);

        locked(&vault).unwrap().lock();
        let status = unlock(&vault, fake(9)).expect("abrir pelo Ledger");
        assert!(!status.locked);

        locked(&vault).unwrap().lock();
        assert!(unlock(&vault, fake(1)).is_err(), "outra carteira");
        assert!(locked(&vault).unwrap().status().unwrap().locked);
        locked(&vault)
            .unwrap()
            .unlock(PASSWORD.to_string())
            .expect("a senha continua abrindo");
    }

    #[test]
    fn the_device_is_not_asked_before_the_password_is_checked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir);

        let never = || -> Opened { panic!("o Ledger nao pode ser chamado com a senha errada") };
        assert!(enable(&vault, "senha-errada-longa", never).is_err());
        assert!(!locked(&vault).unwrap().ledger_enabled());

        let never = || -> Opened { panic!("sem ledger.bin nao ha o que assinar") };
        locked(&vault).unwrap().lock();
        assert!(unlock(&vault, never).is_err());
    }

    #[test]
    fn a_missing_device_reports_an_error_and_changes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir);

        let absent = || -> Opened { Err(anyhow!("Ledger não encontrado")) };
        assert!(enable(&vault, PASSWORD, absent).is_err());
        assert!(!locked(&vault).unwrap().ledger_enabled());
    }
}
