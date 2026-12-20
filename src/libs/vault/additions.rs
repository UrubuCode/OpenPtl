//! Add several records at once, in a single write.
//!
//! One by one, each record would rewrite the vault and become a batch of its own in
//! synchronization; and a failure halfway would leave the import half done.

use super::*;
use crate::libs::known_hosts::{render_trusted_hosts, TrustedHost};
use crate::libs::models::{Group, Placement};

/// What goes in. Every record already comes with an id.
#[derive(Default)]
pub struct Additions {
    pub connections: Vec<ConnectionProfile>,
    pub keychain: Vec<KeychainEntry>,
    pub trusted: Vec<TrustedHost>,
    pub groups: Vec<Group>,
    /// From new connections or from ones that were already at the root.
    pub places: Vec<Placement>,
    /// Id and new name of connections that already exist.
    pub renamed: Vec<(String, String)>,
    /// User and credential for connections, by id, that have no credential.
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
            let session = vault.begin_sync().expect("session");
            vault.pending_batches(&session).expect("batches").len()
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
        vault.add_all(additions).expect("write");
        assert_eq!(batches(&vault), before + 1);

        vault.lock();
        assert!(vault.add_all(Additions::default()).is_err());
        vault.unlock("senha-mestra-longa".into()).expect("open");
        let names: Vec<_> = vault.connections_list().expect("list");
        let mut names: Vec<_> = names.iter().map(|item| item.name.as_str()).collect();
        // Reopened, the vault lists by id, which is random.
        names.sort_unstable();
        assert_eq!(names, ["A", "B"]);
        assert_eq!(vault.keychain_list().expect("keys").len(), 1);
        assert_eq!(vault.trusted_hosts().expect("hosts").len(), 1);
    }
}
