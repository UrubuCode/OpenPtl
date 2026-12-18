//! O que a importação acrescenta ao cofre, sem repetir nem trocar nada.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::Found;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::known_hosts::{known_host_token, TrustedHost};
use crate::libs::models::{
    ConnectionProfile, ConnectionProtocol, Group, KeychainEntry, KeychainEntryType, Placement,
};
use crate::libs::vault::Additions;

/// O que já há no cofre.
#[derive(Default)]
pub struct Existing {
    pub connections: Vec<ConnectionProfile>,
    /// Com as chaves privadas, para reconhecer as repetidas.
    pub keychain: Vec<KeychainEntry>,
    pub trusted: Vec<TrustedHost>,
    pub groups: GroupTree,
}

/// Um servidor na prévia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedHost {
    /// Com a pasta na frente: `Clientes / Loja`.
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
    /// Conexões que já estavam no cofre e vão para a pasta delas.
    pub organized: usize,
}

/// Acha ou cria a pasta de um caminho.
struct Folders<'a> {
    tree: &'a GroupTree,
    made: HashMap<(String, String), String>,
    new: Vec<Group>,
}

impl Folders<'_> {
    fn at(&mut self, path: &[String]) -> String {
        let mut parent = ROOT.to_string();
        for name in path {
            let place = (parent.clone(), name.to_lowercase());
            let known = self.tree.find(&parent, name).map(|group| group.id.clone());
            parent = match known.or_else(|| self.made.get(&place).cloned()) {
                Some(id) => id,
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    self.new.push(Group {
                        id: id.clone(),
                        name: name.clone(),
                        parent_id: parent,
                        created_at: chrono::Utc::now().timestamp(),
                    });
                    self.made.insert(place, id.clone());
                    id
                }
            };
        }
        parent
    }
}

pub fn plan(found: Found, existing: &Existing) -> Plan {
    let Existing {
        connections,
        keychain,
        trusted,
        groups,
    } = existing;
    let mut folders = Folders {
        tree: groups,
        made: HashMap::new(),
        new: Vec::new(),
    };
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
    let known: HashMap<_, _> = known
        .map(|item| (place(&item.host, item.port, &item.username), item))
        .collect();
    let mut places: HashSet<_> = known.keys().cloned().collect();
    let mut hosts = Vec::new();
    for host in found.hosts {
        let spot = place(&host.host, host.port, &host.username);
        let repeated = !places.insert(spot.clone());
        let full_name = host.group.iter().chain([&host.name]);
        let full_name = full_name.cloned().collect::<Vec<_>>().join(" / ");
        // Veio de uma importação anterior, que punha o grupo no nome, ou tem o
        // nome do Termius e está solta: vai para a pasta. Se o usuário já a
        // renomeou ou guardou, fica como ele deixou.
        let mine = known.get(&spot).filter(|item| {
            let loose = groups.group_of(&item.id) == ROOT && !host.group.is_empty();
            loose && (item.name == full_name || item.name == host.name)
        });
        if let Some(item) = mine {
            additions.places.push(Placement {
                id: item.id.clone(),
                group_id: folders.at(&host.group),
            });
            if item.name != host.name {
                additions.renamed.push((item.id.clone(), host.name.clone()));
            }
        }
        let keychain_id = host.key.and_then(|index| key_ids.get(&index).cloned());
        hosts.push(PlannedHost {
            name: full_name,
            address: format!("{}@{}:{}", host.username, host.host, host.port),
            credential: match (&keychain_id, &host.password) {
                (Some(_), _) => "chave SSH",
                (None, Some(_)) => "senha",
                (None, None) => "sem credencial",
            },
            repeated,
        });
        if !repeated {
            let id = uuid::Uuid::new_v4().to_string();
            if !host.group.is_empty() {
                additions.places.push(Placement {
                    id: id.clone(),
                    group_id: folders.at(&host.group),
                });
            }
            additions.connections.push(ConnectionProfile {
                id,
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

    let organized = additions.places.len();
    let added: HashSet<_> = additions.connections.iter().map(|item| &item.id).collect();
    let organized = organized
        - additions
            .places
            .iter()
            .filter(|p| added.contains(&p.id))
            .count();
    additions.groups = folders.new;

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
        organized,
    }
}

#[cfg(test)]
mod tests {
    use super::super::convert::FoundKey;
    use super::super::FoundHost;
    use super::*;
    use crate::libs::models::GroupsBinPayload;

    fn host(name: &str, address: &str, key: Option<usize>) -> FoundHost {
        FoundHost {
            name: name.into(),
            group: Vec::new(),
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

    /// O cofre depois de importar.
    fn after(added: &Additions) -> Existing {
        Existing {
            connections: added.connections.clone(),
            keychain: added.keychain.clone(),
            trusted: added.trusted.clone(),
            groups: GroupTree::new(GroupsBinPayload {
                version: 1,
                groups: added.groups.clone(),
                places: added.places.clone(),
            }),
        }
    }

    #[test]
    fn folders_are_made_once_and_earlier_imports_are_put_in_place() {
        let found = || {
            let mut all = found();
            all.hosts[0].group = vec!["Clientes".into(), "Marke".into()];
            all.hosts[1].group = vec!["clientes".into()];
            all
        };
        let first = plan(found(), &Existing::default()).additions;
        assert_eq!(first.groups.len(), 2);
        let vault = after(&first);
        let label = |at: usize| {
            let id = &first.connections[at].id;
            vault.groups.label(vault.groups.group_of(id))
        };
        assert_eq!(
            (label(0).as_str(), label(1).as_str()),
            ("Clientes / Marke", "Clientes")
        );
        let again = plan(found(), &vault);
        assert!(again.additions.groups.is_empty() && again.additions.places.is_empty());

        // Como a primeira versão importava: o grupo no nome, sem pasta.
        let mut old = after(&first);
        old.groups = GroupTree::default();
        old.connections[0].name = "Clientes / Marke / A".into();
        old.connections[1].name = "Meu nome".into();
        let fixed = plan(found(), &old);
        assert_eq!(fixed.organized, 1, "a renomeada pelo usuário fica");
        let renamed = &fixed.additions.renamed;
        assert_eq!(renamed, &[(old.connections[0].id.clone(), "A".to_string())]);
        assert!(fixed.additions.connections.is_empty());
    }

    #[test]
    fn an_empty_vault_receives_each_thing_once() {
        let plan = plan(found(), &Existing::default());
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
        let first = plan(found(), &Existing::default()).additions;
        let again = plan(found(), &after(&first));
        let added = &again.additions;
        assert!(added.connections.is_empty() && added.keychain.is_empty());
        assert!(added.trusted.is_empty() && again.conflicts == 0);

        let changed = plan(
            found(),
            &Existing {
                trusted: vec![trusted("a.exemplo", "OUTRA")],
                ..Existing::default()
            },
        );
        assert_eq!((changed.conflicts, changed.additions.trusted.len()), (1, 1));
        // A chave já estava no cofre: a conexão usa a que existe.
        let mine = plan(
            found(),
            &Existing {
                keychain: first.keychain.clone(),
                ..Existing::default()
            },
        )
        .additions;
        assert!(mine.keychain.is_empty());
        let used = mine.connections[0].keychain_id.as_ref();
        assert_eq!(used, Some(&first.keychain[0].id));
    }
}
