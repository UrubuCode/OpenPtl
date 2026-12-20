//! What the import adds to the vault, without repeating or replacing anything.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::Found;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::known_hosts::{known_host_token, TrustedHost};
use crate::libs::models::{
    ConnectionProfile, ConnectionProtocol, Group, KeychainEntry, KeychainEntryType, Placement,
};
use crate::libs::vault::Additions;

/// What is already in the vault.
#[derive(Default)]
pub struct Existing {
    /// With the credentials, to know which ones are missing.
    pub connections: Vec<ConnectionProfile>,
    /// With the private keys, to recognize the repeated ones.
    pub keychain: Vec<KeychainEntry>,
    pub trusted: Vec<TrustedHost>,
    pub groups: GroupTree,
}

/// A server in the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedHost {
    /// With the folder in front: `Clients / Shop`.
    pub name: String,
    pub address: String,
    pub credential: &'static str,
    /// There is already a connection with this address, port and user.
    pub repeated: bool,
}

pub struct Plan {
    pub additions: Additions,
    pub hosts: Vec<PlannedHost>,
    /// Servers the vault already trusts with another key. They stay as they are: it may
    /// be a legitimate change or not, and the user decides when connecting.
    pub conflicts: usize,
    pub unreadable: usize,
    pub dropped_passwords: usize,
    /// Connections that were already in the vault and go to their folder.
    pub organized: usize,
    /// Connections that were in the vault with nothing to enter with.
    pub completed: usize,
}

/// Finds or creates the folder of a path.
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
                        // Imported entries come in with the default: Termius does not store
                        // a colour or an icon for a group, and inventing one here would be
                        // saying the choice came from there.
                        ..Group::default()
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
        let full_name = host.group.iter().chain([&host.name]);
        let full_name = full_name.cloned().collect::<Vec<_>>().join(" / ");
        let keychain_id = host.key.and_then(|index| key_ids.get(&index).cloned());
        // Already in the vault, but with no credential, and maybe with no user.
        let has_credential = keychain_id.is_some() || host.password.is_some();
        let lacking = connections.iter().find(|item| {
            let same_user = item.username == host.username
                || (item.username.is_empty()
                    && !known.contains_key(&spot)
                    && (item.name == full_name || item.name == host.name));
            let bare =
                item.password.is_none() && item.private_key.is_none() && item.keychain_id.is_none();
            let same_place = place(&item.host, item.port, "") == place(&host.host, host.port, "");
            let done = additions.completed.iter().any(|c| c.id == item.id);
            has_credential && bare && same_place && same_user && !done
        });
        if let Some(item) = lacking {
            additions.completed.push(ConnectionProfile {
                id: item.id.clone(),
                username: host.username.clone(),
                password: host.password.clone(),
                keychain_id: keychain_id.clone(),
                ..ConnectionProfile::default()
            });
        }
        let repeated = !places.insert(spot.clone()) || lacking.is_some();
        // Came from an earlier import, which put the group in the name, or has the
        // Termius name and is loose: it goes to the folder. If the user already
        // renamed or stored it, it stays as they left it.
        let mine = known.get(&spot).copied().or(lacking).filter(|item| {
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
        hosts.push(PlannedHost {
            name: full_name,
            address: format!("{}@{}:{}", host.username, host.host, host.port),
            credential: match (&keychain_id, &host.password) {
                // Identifiers, not labels: the interface compares them and
                // translates them where it draws them. They used to be the
                // Portuguese sentence itself, so the comparison and the text
                // were the same string and neither could change alone.
                (Some(_), _) => "ssh_key",
                (None, Some(_)) => "password",
                (None, None) => "none",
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
    let completed = additions.completed.len();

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
        completed,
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

    /// The vault after importing.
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

        // As the first version imported: the group in the name, with no folder.
        let mut old = after(&first);
        old.groups = GroupTree::default();
        old.connections[0].name = "Clientes / Marke / A".into();
        old.connections[1].name = "Meu nome".into();
        let fixed = plan(found(), &old);
        assert_eq!(fixed.organized, 1, "the one renamed by the user stays");
        let renamed = &fixed.additions.renamed;
        assert_eq!(renamed, &[(old.connections[0].id.clone(), "A".to_string())]);
        assert!(fixed.additions.connections.is_empty());
    }

    #[test]
    fn a_connection_without_credential_is_completed_and_not_repeated() {
        let mut vault = after(&plan(found(), &Existing::default()).additions);
        for (at, user) in [(0, ""), (1, "maria")] {
            let item = &mut vault.connections[at];
            item.username = user.into();
            (item.password, item.keychain_id) = (None, None);
        }
        let fixed = plan(found(), &vault);
        assert!(fixed.additions.connections.is_empty());
        assert_eq!(fixed.completed, 2);
        let [first, second] = fixed.additions.completed.as_slice() else {
            panic!("duas");
        };
        assert_eq!(first.id, vault.connections[0].id);
        assert!(first.username == "maria" && first.keychain_id.is_some());
        assert!(second.password.is_some());

        // With another name and no user, there is no way to know it is the same.
        vault.connections[0].name = "Outra".into();
        assert_eq!(plan(found(), &vault).additions.connections.len(), 1);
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
        assert_eq!(password.expect("password").expose(), "senha");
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
        // The key was already in the vault: the connection uses the one that exists.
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
