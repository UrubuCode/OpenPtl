//! Acrescentar vários registros de uma vez, numa gravação só.
//!
//! Um por um, cada registro regravaria o cofre e viraria um lote próprio na
//! sincronização; e uma falha no meio deixaria a importação pela metade.

use super::*;
use crate::libs::known_hosts::{render_trusted_hosts, TrustedHost};
use crate::libs::models::{Group, Placement};

/// O que entra. Todo registro já vem com id.
#[derive(Default)]
pub struct Additions {
    pub connections: Vec<ConnectionProfile>,
    pub keychain: Vec<KeychainEntry>,
    pub trusted: Vec<TrustedHost>,
    pub groups: Vec<Group>,
    /// De conexões novas ou das que já estavam na raiz.
    pub places: Vec<Placement>,
    /// Id e nome novo de conexões que já existem.
    pub renamed: Vec<(String, String)>,
    /// Usuário e credencial para conexões, por id, que não têm credencial.
    pub completed: Vec<ConnectionProfile>,
}

impl VaultManager {
    pub fn add_all(&mut self, additions: Additions) -> Result<()> {
        self.assert_unlocked()?;
        if !additions.trusted.is_empty() {
            let mut hosts = self.trusted_hosts()?;
            hosts.extend(additions.trusted);
            let content = render_trusted_hosts(&hosts);
            self.write_known_hosts_store(&content)?;
            self.write_known_hosts_file(&content)?;
        }
        if !additions.groups.is_empty() || !additions.places.is_empty() {
            let mut folders = self.read_groups_store()?;
            folders.groups.extend(additions.groups);
            folders.places.extend(additions.places);
            self.write_groups_store(&folders)?;
        }
        let payload = self.payload_mut()?;
        for (id, name) in additions.renamed {
            if let Some(item) = payload.connections.iter_mut().find(|item| item.id == id) {
                item.name = name;
            }
        }
        for found in additions.completed {
            let bare = |item: &&mut ConnectionProfile| {
                item.id == found.id
                    && item.password.is_none()
                    && item.private_key.is_none()
                    && item.keychain_id.is_none()
            };
            if let Some(item) = payload.connections.iter_mut().find(bare) {
                item.username = found.username;
                item.password = found.password;
                item.keychain_id = found.keychain_id;
            }
        }
        payload.connections.extend(additions.connections);
        payload.connections.sort_by(|a, b| a.name.cmp(&b.name));
        payload.keychain.extend(additions.keychain);
        payload.keychain.sort_by(|a, b| a.name.cmp(&b.name));
        touch_local_change(payload);
        self.persist()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;

    #[test]
    fn everything_lands_in_one_batch_and_survives_locking() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init("senha-mestra-longa".into()).expect("init");
        let batches = |vault: &VaultManager| {
            let session = vault.begin_sync().expect("sessao");
            vault.pending_batches(&session).expect("lotes").len()
        };
        let before = batches(&vault);

        let id = || uuid::Uuid::new_v4().to_string();
        let profile = |name: &str| ConnectionProfile {
            id: id(),
            name: name.into(),
            host: "10.0.0.1".into(),
            port: 22,
            ..ConnectionProfile::default()
        };
        let additions = Additions {
            connections: vec![profile("B"), profile("A")],
            keychain: vec![KeychainEntry {
                id: id(),
                name: "Chave".into(),
                private_key: Some("privada".into()),
                ..KeychainEntry::default()
            }],
            trusted: vec![TrustedHost {
                host: "10.0.0.1".into(),
                port: 22,
                key_type: "ssh-ed25519".into(),
                key: "AAAA".into(),
                marker: String::new(),
            }],
            ..Additions::default()
        };
        vault.add_all(additions).expect("gravar");
        assert_eq!(batches(&vault), before + 1);

        vault.lock();
        assert!(vault.add_all(Additions::default()).is_err());
        vault.unlock("senha-mestra-longa".into()).expect("abrir");
        let names: Vec<_> = vault.connections_list().expect("lista");
        let mut names: Vec<_> = names.iter().map(|item| item.name.as_str()).collect();
        // Reaberto, o cofre lista por id, que é sorteado.
        names.sort_unstable();
        assert_eq!(names, ["A", "B"]);
        assert_eq!(vault.keychain_list().expect("chaves").len(), 1);
        assert_eq!(vault.trusted_hosts().expect("hosts").len(), 1);
    }
}
