//! O que a importação acrescenta ao cofre, sem repetir nem trocar nada.

use std::collections::{BTreeMap, HashSet};

use super::Found;
use crate::libs::known_hosts::{known_host_token, TrustedHost};
use crate::libs::models::{
    ConnectionProfile, ConnectionProtocol, KeychainEntry, KeychainEntryType,
};
use crate::libs::vault::Additions;

/// Um servidor na prévia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedHost {
    pub name: String,
    pub address: String,
    pub credential: &'static str,
    /// Já há conexão com este endereço, porta e usuário.
    pub repeated: bool,
}

pub struct Plan {
    pub additions: Additions,
    pub hosts: Vec<PlannedHost>,
    /// Servidores que o cofre já confia com outra chave. Ficam como estão: pode
    /// ser troca legítima ou não, e quem decide é o usuário ao conectar.
    pub conflicts: usize,
    pub unreadable: usize,
    pub dropped_passwords: usize,
}

/// `keychain` precisa vir com as chaves privadas, para reconhecer as repetidas.
pub fn plan(
    found: Found,
    connections: &[ConnectionProfile],
    keychain: &[KeychainEntry],
    trusted: &[TrustedHost],
) -> Plan {
    let mut additions = Additions::default();
    let mut key_ids = BTreeMap::new();
    for (index, key) in found.keys {
        let known = keychain.iter().chain(&additions.keychain);
        let mut known = known.filter(|entry| entry.private_key.as_ref() == Some(&key.private_key));
        if let Some(entry) = known.next() {
            key_ids.insert(index, entry.id.clone());
            continue;
        }
        let entry = KeychainEntry {
            id: uuid::Uuid::new_v4().to_string(),
            name: key.name,
            entry_type: KeychainEntryType::SshKey,
            password: None,
            private_key: Some(key.private_key),
            public_key: Some(key.public_key).filter(|text| !text.trim().is_empty()),
            passphrase: key.passphrase.map(|text| text.expose().to_string()),
            created_at: chrono::Utc::now().timestamp(),
        };
        key_ids.insert(index, entry.id.clone());
        additions.keychain.push(entry);
    }

    let place = |host: &str, port: u16, username: &str| {
        (
            host.trim().to_lowercase(),
            port,
            username.trim().to_string(),
        )
    };
    let known = connections.iter();
    let mut places: HashSet<_> = known.map(|c| place(&c.host, c.port, &c.username)).collect();
    let mut hosts = Vec::new();
    for host in found.hosts {
        let repeated = !places.insert(place(&host.host, host.port, &host.username));
        let keychain_id = host.key.and_then(|index| key_ids.get(&index).cloned());
        hosts.push(PlannedHost {
            name: host.name.clone(),
            address: format!("{}@{}:{}", host.username, host.host, host.port),
            credential: match (&keychain_id, &host.password) {
                (Some(_), _) => "chave SSH",
                (None, Some(_)) => "senha",
                (None, None) => "sem credencial",
            },
            repeated,
        });
        if !repeated {
            additions.connections.push(ConnectionProfile {
                id: uuid::Uuid::new_v4().to_string(),
                name: host.name,
                host: host.host,
                port: host.port,
                username: host.username,
                password: host.password,
                private_key: None,
                keychain_id,
                remote_path: None,
                protocols: vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp],
            });
        }
    }

    let mut conflicts = 0;
    let mut seen: HashSet<String> = trusted.iter().map(TrustedHost::record_id).collect();
    let pair = |host: &TrustedHost| {
        (
            known_host_token(&host.host, host.port),
            host.key_type.clone(),
        )
    };
    let taken: HashSet<_> = trusted.iter().map(pair).collect();
    for host in found.trusted {
        if !seen.insert(host.record_id()) {
            continue;
        }
        if taken.contains(&pair(&host)) {
            conflicts += 1;
            continue;
        }
        additions.trusted.push(host);
    }

    Plan {
        additions,
        hosts,
        conflicts,
        unreadable: found.unreadable,
        dropped_passwords: found.dropped_passwords,
    }
}

#[cfg(test)]
mod tests {
    use super::super::convert::FoundKey;
    use super::super::FoundHost;
    use super::*;

    fn host(name: &str, address: &str, key: Option<usize>) -> FoundHost {
        FoundHost {
            name: name.into(),
            host: address.into(),
            port: 22,
            username: "maria".into(),
            password: key.is_none().then(|| "senha".into()),
            key,
        }
    }

    fn trusted(host: &str, key: &str) -> TrustedHost {
        TrustedHost {
            host: host.into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            key: key.into(),
            marker: String::new(),
        }
    }

    fn found() -> Found {
        let key = FoundKey {
            name: "Pessoal".into(),
            private_key: "privada".into(),
            public_key: " ".into(),
            passphrase: Some("frase".into()),
        };
        Found {
            hosts: vec![
                host("A", "a.exemplo", Some(4)),
                host("B", "b.exemplo", None),
                host("B de novo", "B.exemplo", None),
            ],
            keys: BTreeMap::from([(4, key)]),
            trusted: vec![trusted("a.exemplo", "AAAA"), trusted("b.exemplo", "BBBB")],
            ..Found::default()
        }
    }

    #[test]
    fn an_empty_vault_receives_each_thing_once() {
        let plan = plan(found(), &[], &[], &[]);
        let added = &plan.additions;
        assert_eq!((added.connections.len(), added.keychain.len()), (2, 1));
        assert_eq!(added.trusted.len(), 2);
        let key = &added.keychain[0];
        assert_eq!(added.connections[0].keychain_id.as_ref(), Some(&key.id));
        assert_eq!(key.passphrase.as_deref(), Some("frase"));
        assert!(key.public_key.is_none());
        let password = added.connections[1].password.as_ref();
        assert_eq!(password.expect("senha").expose(), "senha");
        let repeated: Vec<_> = plan.hosts.iter().map(|host| host.repeated).collect();
        assert_eq!(repeated, [false, false, true]);
    }

    #[test]
    fn importing_again_adds_nothing_and_never_replaces_a_trusted_key() {
        let first = plan(found(), &[], &[], &[]).additions;
        let again = plan(found(), &first.connections, &first.keychain, &first.trusted);
        let added = &again.additions;
        assert!(added.connections.is_empty() && added.keychain.is_empty());
        assert!(added.trusted.is_empty() && again.conflicts == 0);

        let changed = plan(found(), &[], &[], &[trusted("a.exemplo", "OUTRA")]);
        assert_eq!((changed.conflicts, changed.additions.trusted.len()), (1, 1));
        // A chave já estava no cofre: a conexão usa a que existe.
        let mine = plan(found(), &[], &first.keychain, &[]).additions;
        assert!(mine.keychain.is_empty());
        let used = mine.connections[0].keychain_id.as_ref();
        assert_eq!(used, Some(&first.keychain[0].id));
    }
}
