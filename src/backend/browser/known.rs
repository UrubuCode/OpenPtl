//! Which extensions may ask to unlock.
//!
//! The list that authorizes logins lives in the vault, and while it is locked
//! it cannot be read. Without this other list, any program of the user could
//! burn the password attempts or make the Ledger ask for confirmation. Only
//! digests of the keys are kept here, in the system keychain; being on this
//! list gives access to no login at all.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};

use crate::constants::APP_KEYRING_SERVICE;
use crate::libs::secret_store;

pub(super) struct KnownExtensions {
    entry: String,
    /// `None` until the first read of the keychain.
    digests: Mutex<Option<BTreeSet<String>>>,
}

fn digest(key: &[u8]) -> String {
    let hash = Sha256::digest(key);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl KnownExtensions {
    pub(super) fn new(entry: String) -> Self {
        Self {
            entry,
            // Tests never touch the system keychain.
            digests: Mutex::new(cfg!(test).then(BTreeSet::new)),
        }
    }

    pub(super) fn contains(&self, key: &[u8]) -> bool {
        self.load()
            .is_ok_and(|known| known.as_ref().is_some_and(|set| set.contains(&digest(key))))
    }

    pub(super) fn remember(&self, key: &[u8]) -> Result<()> {
        self.change(|set| set.insert(digest(key)))
    }

    pub(super) fn forget(&self, key: &[u8]) -> Result<()> {
        self.change(|set| set.remove(&digest(key)))
    }

    fn load(&self) -> Result<MutexGuard<'_, Option<BTreeSet<String>>>> {
        let mut known = self
            .digests
            .lock()
            .map_err(|_| anyhow!("Extension list inconsistent"))?;
        if known.is_none() {
            let stored = secret_store::get(APP_KEYRING_SERVICE, &self.entry).unwrap_or_default();
            *known = Some(stored.split_whitespace().map(str::to_string).collect());
        }
        Ok(known)
    }

    /// Writes only if something changed.
    fn change(&self, apply: impl FnOnce(&mut BTreeSet<String>) -> bool) -> Result<()> {
        let mut known = self.load()?;
        let set = known.get_or_insert_with(BTreeSet::new);
        if !apply(set) || cfg!(test) {
            return Ok(());
        }
        let text = set.iter().cloned().collect::<Vec<_>>().join(" ");
        secret_store::set(APP_KEYRING_SERVICE, &self.entry, &text)
    }
}
