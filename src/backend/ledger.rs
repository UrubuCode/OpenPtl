//! Unlocking the vault with a Ledger.
//!
//! The device waits up to two minutes for the owner to confirm. That is why
//! each operation runs on a blocking runtime thread and in three beats: it
//! takes the challenge with the vault locked for an instant, talks to the
//! Ledger WITHOUT holding the vault, and only then returns to it with the
//! signature. Holding the vault during the wait would stop the inactivity
//! clock and the rest of the interface.
//!
//! The signature never leaves here: it lives in `Zeroizing` between the
//! device and the vault, and no error message carries it.

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

use super::Backend;
use crate::libs::ledger::{self, Transport};
use crate::libs::models::VaultStatus;
use crate::libs::vault::{LedgerInfo, VaultManager};

/// What the interface needs to know to offer the Ledger.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerAvailability {
    /// There is a transport on this platform. On mobile it is always false.
    pub supported: bool,
    /// The selected vault has a `ledger.bin`.
    pub enabled: bool,
    /// Address of the wallet that opens the vault, so the owner can recognize
    /// it.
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

    /// Opens the selected vault with the connected Ledger.
    pub fn ledger_unlock<F>(&self, on_done: F)
    where
        F: FnOnce(Result<VaultStatus>) + Send + 'static,
    {
        let vault = Arc::clone(&self.vault);
        self.runtime
            .spawn_blocking(move || on_done(unlock(&vault, ledger::open_transport)));
    }

    /// Enables the Ledger on the open vault. The master password is checked
    /// before the device is called.
    pub fn ledger_enable<F>(&self, password: String, on_done: F)
    where
        F: FnOnce(Result<LedgerInfo>) + Send + 'static,
    {
        let password = Zeroizing::new(password);
        let vault = Arc::clone(&self.vault);
        self.runtime
            .spawn_blocking(move || on_done(enable(&vault, &password, ledger::open_transport)));
    }

    /// Deletes `ledger.bin`. The password still opens the vault.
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
        return Err(anyhow!("Ledger unavailable on this platform"));
    }
    let challenge = locked(vault)?.ledger_begin_enable(password)?;

    let mut transport = open()?;
    let address = ledger::address(transport.as_mut(), &challenge.path)?;
    // Twice, as `chaves` does: if the device does not always sign the same
    // way, the signature is no good as a key, and it is better to find out
    // now than when opening the vault.
    let first =
        ledger::sign_personal_message(transport.as_mut(), &challenge.path, &challenge.message)?;
    let second =
        ledger::sign_personal_message(transport.as_mut(), &challenge.path, &challenge.message)?;
    drop(transport);
    if *first != *second {
        return Err(anyhow!(
            "The Ledger gave different signatures; it is not safe to use it as a key"
        ));
    }

    locked(vault)?.ledger_enable(&challenge, &address, &first)
}

fn locked(vault: &Mutex<VaultManager>) -> Result<MutexGuard<'_, VaultManager>> {
    vault
        .lock()
        .map_err(|_| anyhow!("Vault state became inconsistent"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::ledger::fake::{FakeLedger, FAKE_ADDRESS};

    const PASSWORD: &str = "senha-mestre-longa";

    fn vault_in(dir: &tempfile::TempDir) -> Mutex<VaultManager> {
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("open");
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

        let info = enable(&vault, PASSWORD, fake(9)).expect("enable");
        assert_eq!(info.address, FAKE_ADDRESS);

        locked(&vault).unwrap().lock();
        let status = unlock(&vault, fake(9)).expect("open with the Ledger");
        assert!(!status.locked);

        locked(&vault).unwrap().lock();
        assert!(unlock(&vault, fake(1)).is_err(), "another wallet");
        assert!(locked(&vault).unwrap().status().unwrap().locked);
        locked(&vault)
            .unwrap()
            .unlock(PASSWORD.to_string())
            .expect("the password still opens it");
    }

    #[test]
    fn the_device_is_not_asked_before_the_password_is_checked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir);

        let never =
            || -> Opened { panic!("the Ledger must not be called with the wrong password") };
        assert!(enable(&vault, "senha-errada-longa", never).is_err());
        assert!(!locked(&vault).unwrap().ledger_enabled());

        let never = || -> Opened { panic!("without ledger.bin there is nothing to sign") };
        locked(&vault).unwrap().lock();
        assert!(unlock(&vault, never).is_err());
    }

    #[test]
    fn a_missing_device_reports_an_error_and_changes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir);

        let absent = || -> Opened { Err(anyhow!("Ledger not found")) };
        assert!(enable(&vault, PASSWORD, absent).is_err());
        assert!(!locked(&vault).unwrap().ledger_enabled());
    }
}
