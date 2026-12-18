//! Quais extensões podem pedir para destrancar.
//!
//! A lista que autoriza os logins fica no cofre, e trancado ela não se lê. Sem
//! esta outra, qualquer programa do usuário poderia gastar as tentativas de
//! senha ou fazer o Ledger pedir confirmação. Aqui ficam só resumos das chaves,
//! no chaveiro do sistema; estar nesta lista não dá acesso a login nenhum.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};

use crate::constants::APP_KEYRING_SERVICE;
use crate::libs::secret_store;

pub(super) struct KnownExtensions {
    entry: String,
    /// `None` até a primeira leitura do chaveiro.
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
            // Teste nunca toca o chaveiro do sistema.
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
            .map_err(|_| anyhow!("Lista de extensões inconsistente"))?;
        if known.is_none() {
            let stored = secret_store::get(APP_KEYRING_SERVICE, &self.entry).unwrap_or_default();
            *known = Some(stored.split_whitespace().map(str::to_string).collect());
        }
        Ok(known)
    }

    /// Grava só se algo mudou.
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
