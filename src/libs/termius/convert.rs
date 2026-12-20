//! From Termius records to what OpenPtl stores.

use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::indexeddb::Databases;
use super::Key;
use crate::libs::known_hosts::{parse_trusted_hosts, TrustedHost};
use crate::libs::models::SecretString;
use crate::libs::ssh::certificate::is_certificate;

pub struct FoundHost {
    pub name: String,
    /// Folder names, from the root down to its own.
    pub group: Vec<String>,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<SecretString>,
    /// Position in `Found::keys`.
    pub key: Option<usize>,
}

pub struct FoundKey {
    pub name: String,
    pub private_key: SecretString,
    pub public_key: String,
    pub passphrase: Option<SecretString>,
}

#[derive(Default)]
pub struct Found {
    pub hosts: Vec<FoundHost>,
    pub keys: BTreeMap<usize, FoundKey>,
    pub trusted: Vec<TrustedHost>,
    /// Records that could not be opened. The user needs to know they are missing.
    pub unreadable: usize,
    /// Servers with a key and a password: only one credential fits here, and the key stays.
    pub dropped_passwords: usize,
}

const TABLES: [&str; 6] = [
    "hosts",
    "ssh_configs",
    "ssh_identities",
    "keys",
    "groups",
    "known_hosts",
];

pub(super) fn convert(databases: &Databases, key: &Key) -> Result<Found> {
    let reader = Records { databases, key };
    let total: usize = TABLES.iter().map(|name| databases.rows(name).len()).sum();
    if total == 0 {
        return Err(anyhow!("There is no Termius data this can read."));
    }
    let mut found = Found {
        unreadable: TABLES.iter().map(|name| databases.unreadable(name)).sum(),
        ..Found::default()
    };

    for (index, record) in databases.rows("keys").iter().enumerate() {
        if is_deleted(record) {
            continue;
        }
        match reader.key(record) {
            Ok(Some(key)) => drop(found.keys.insert(index, key)),
            Ok(None) => {}
            Err(_) => found.unreadable += 1,
        }
    }
    for record in databases.rows("hosts") {
        if is_deleted(record) {
            continue;
        }
        match reader.host(record, &found.keys) {
            Ok(Some((host, dropped))) => {
                found.dropped_passwords += usize::from(dropped);
                found.hosts.push(host);
            }
            Ok(None) => {}
            Err(_) => found.unreadable += 1,
        }
    }
    for record in databases.rows("known_hosts") {
        if is_deleted(record) {
            continue;
        }
        match reader.trusted(record) {
            Ok(line) => found.trusted.extend(parse_trusted_hosts(&line)),
            Err(_) => found.unreadable += 1,
        }
    }
    found
        .hosts
        .sort_by_key(|host| (host.group.clone(), host.name.to_lowercase()));
    Ok(found)
}

/// Deleted here and not yet in the account: it must not come back this way.
fn is_deleted(record: &Value) -> bool {
    let status = record["status"].as_str().unwrap_or_default();
    status.starts_with("DELETE")
}

fn points_to(reference: &Value, record: &Value) -> bool {
    ["local_id", "id"]
        .iter()
        .any(|name| !reference[name].is_null() && reference[name] == record[name])
}

struct Records<'a> {
    databases: &'a Databases,
    key: &'a Key,
}

impl<'a> Records<'a> {
    /// The record `reference` points at. Not every record has both
    /// numbers: the local one is missing on what came from the account, and the other on what has not
    /// uploaded yet.
    fn follow(&self, table: &str, reference: &Value) -> Option<(usize, &'a Value)> {
        let rows = self.databases.rows(table).iter().enumerate();
        let mut rows = rows.filter(|(_, record)| !is_deleted(record));
        rows.find(|(_, record)| points_to(reference, record))
    }

    /// With what the server is entered.
    ///
    /// The configuration's reference may point to an identity that no longer
    /// exists, and then the one that counts is in `ssh_config_identities`.
    fn identity(&self, config: &Value) -> Result<Option<&'a Value>> {
        let direct = self.follow("ssh_identities", &config["identity"]);
        let direct = direct.map(|(_, identity)| identity);
        let links = self.databases.rows("ssh_config_identities").iter();
        let links =
            links.filter(|link| !is_deleted(link) && points_to(&link["ssh_config"], config));
        let linked = links.filter_map(|link| self.follow("ssh_identities", &link["identity"]));
        let mut password_only = None;
        for identity in direct
            .into_iter()
            .chain(linked.map(|(_, identity)| identity))
        {
            let direct = direct.is_some_and(|direct| std::ptr::eq(direct, identity));
            let has_key = self.follow("keys", &identity["ssh_key"]).is_some();
            let has_password = self.secret(identity, "password")?.is_some();
            if has_key || (direct && has_password) {
                return Ok(Some(identity));
            }
            if has_password {
                password_only.get_or_insert(identity);
            }
        }
        Ok(password_only.or(direct))
    }

    /// The field, opened. Empty when it does not exist.
    ///
    /// The fields repeat what is in `content`; this one fills in those that are missing.
    fn text(&self, record: &Value, field: &str) -> Result<String> {
        let direct = self.key.open(&record[field])?;
        if !direct.is_empty() {
            return Ok(direct.to_string());
        }
        let content = self.content(record)?;
        Ok(content[field].as_str().unwrap_or_default().to_string())
    }

    fn content(&self, record: &Value) -> Result<Value> {
        let content = self.key.open(&record["content"])?;
        if content.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&content)?)
    }

    fn secret(&self, record: &Value, field: &str) -> Result<Option<SecretString>> {
        let text = self.text(record, field)?;
        Ok((!text.is_empty()).then(|| SecretString::from(text)))
    }

    fn key(&self, record: &Value) -> Result<Option<FoundKey>> {
        // Without the private part there is nothing to enter with: a hardware key.
        let Some(private_key) = self.secret(record, "private_key")? else {
            return Ok(None);
        };
        let name = self.text(record, "label")?;
        Ok(Some(FoundKey {
            name: match name.trim() {
                "" => "Chave do Termius".into(),
                name => name.into(),
            },
            private_key,
            public_key: match self.certificate(record)? {
                // The certificate contains the public key.
                found if is_certificate(&found) => found,
                _ => self.text(record, "public_key")?,
            },
            passphrase: self.secret(record, "passphrase")?,
        }))
    }

    /// The certificate of this key, or empty.
    fn certificate(&self, key: &Value) -> Result<String> {
        let mut all = self.databases.rows("ssh_certificates").iter();
        let found = all.find(|item| !is_deleted(item) && points_to(&item["ssh_key"], key));
        found.map_or(Ok(String::new()), |item| self.text(item, "certificate"))
    }

    /// And whether a password was left out because there is also a key.
    fn host(
        &self,
        record: &Value,
        keys: &BTreeMap<usize, FoundKey>,
    ) -> Result<Option<(FoundHost, bool)>> {
        let address = self.text(record, "address")?.trim().to_string();
        let config = self.follow("ssh_configs", &record["ssh_config"]);
        // Without an address, or telnet only.
        let (false, Some((_, config))) = (address.is_empty(), config) else {
            return Ok(None);
        };
        let port = match &config["port"] {
            Value::Null => self.content(config)?["port"].take(),
            port => port.clone(),
        };
        let port = port.as_u64().and_then(|port| u16::try_from(port).ok());
        let mut host = FoundHost {
            name: match self.text(record, "label")?.trim() {
                "" => address.clone(),
                label => label.to_string(),
            },
            group: self.group(record)?,
            host: address,
            port: port.filter(|port| *port != 0).unwrap_or(22),
            username: String::new(),
            password: None,
            key: None,
        };
        let mut dropped = false;
        if let Some(identity) = self.identity(config)? {
            host.username = self.text(identity, "username")?;
            host.password = self.secret(identity, "password")?;
            let key = self.follow("keys", &identity["ssh_key"]);
            host.key = key.map(|(index, _)| index).filter(|i| keys.contains_key(i));
            if host.key.is_some() {
                dropped = host.password.take().is_some();
            }
        }
        Ok(Some((host, dropped)))
    }

    fn group(&self, record: &Value) -> Result<Vec<String>> {
        let mut path = Vec::new();
        let mut group = self.follow("groups", &record["group"]);
        while let Some((_, found)) = group {
            let label = self.text(found, "label")?.trim().to_string();
            if !label.is_empty() {
                path.insert(0, label);
            }
            // A cycle should not exist, and it must not trap the reading.
            if path.len() > 8 {
                break;
            }
            group = self.follow("groups", &found["parent_group"]);
        }
        Ok(path)
    }

    /// A line of `known_hosts`.
    fn trusted(&self, record: &Value) -> Result<String> {
        let marker = record["marker"].as_str().unwrap_or_default();
        let names = self.text(record, "hostnames")?;
        let key = self.text(record, "key")?;
        let line = format!("{marker} {} {}", names.trim(), key.trim());
        // A line break here would create a second line, with another server.
        if line.contains(['\n', '\r']) {
            return Err(anyhow!("unexpected line"));
        }
        Ok(line)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{indexeddb, leveldb, read_with};
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use crypto_secretbox::{aead::Aead, KeyInit, XSalsa20Poly1305};
    use serde_json::json;

    const KEY: [u8; 32] = [7; 32];

    fn seal(text: &str) -> Value {
        let nonce = [9; 24];
        let cipher = XSalsa20Poly1305::new(&KEY.into());
        let sealed = cipher.encrypt(&nonce.into(), text.as_bytes());
        let envelope = [&[4, 0][..], &nonce, &sealed.expect("encrypt")].concat();
        json!(STANDARD.encode(envelope))
    }

    fn write(folder: &std::path::Path, databases: &[(&str, Vec<Value>)]) {
        let entries = indexeddb::tests::encode(databases);
        let changes: Vec<(&[u8], Option<&[u8]>)> = entries
            .iter()
            .map(|(key, value)| (key.as_slice(), Some(value.as_slice())))
            .collect();
        leveldb::tests::write_log(folder, &changes);
    }

    /// A fake Termius for the rehearsal with the window.
    pub fn write_sample(folder: &std::path::Path) {
        std::fs::create_dir_all(folder).expect("folder");
        write(folder, &sample());
        std::fs::write(folder.join("chave"), STANDARD.encode(KEY)).expect("key");
    }

    fn load(databases: &[(&str, Vec<Value>)], key: [u8; 32]) -> Result<Found> {
        let dir = tempfile::tempdir().expect("temp dir");
        write(dir.path(), databases);
        read_with(dir.path(), &Key::new(&STANDARD.encode(key)).expect("key"))
    }

    fn sample() -> Vec<(&'static str, Vec<Value>)> {
        let reference = |id: u32| json!({ "local_id": id, "id": id + 100 });
        let host = |label: &str, address: &str, config: Value, group: Value| {
            json!({ "label": seal(label), "address": seal(address), "ssh_config": config,
                    "group": group, "status": "SYNCHRONIZED" })
        };
        let mut gone = host("Excluído", "10.0.0.9", reference(1), Value::Null);
        gone["status"] = json!("DELETE_FAILED");
        vec![
            (
                "hosts",
                vec![
                    host("Loja", "10.0.0.1", reference(1), reference(2)),
                    // Only the account number, and no name.
                    host("", "srv.exemplo", json!({ "id": 102 }), Value::Null),
                    host("Só telnet", "10.0.0.3", Value::Null, Value::Null),
                    gone,
                ],
            ),
            (
                "ssh_configs",
                vec![
                    json!({ "identity": { "local_id": 1 },
                            "content": seal(r#"{"port":2222}"#) }),
                    json!({ "id": 102, "identity": reference(2) }),
                ],
            ),
            (
                "ssh_identities",
                vec![
                    json!({ "local_id": 1, "username": seal("maria"), "password": seal("senha"),
                            "ssh_key": Value::Null }),
                    // Key and password at the same time.
                    json!({ "local_id": 2, "password": seal("sobra"), "ssh_key": reference(1),
                            "content": seal(r#"{"username":"joão"}"#) }),
                ],
            ),
            (
                "keys",
                vec![json!({ "local_id": 1, "label": seal("Pessoal"),
                             "private_key": seal("-----BEGIN"), "public_key": seal(""),
                             "passphrase": seal("frase") })],
            ),
            (
                "groups",
                vec![
                    json!({ "local_id": 1, "label": seal("Clientes") }),
                    json!({ "local_id": 2, "label": seal("Marke"), "parent_group": reference(1) }),
                ],
            ),
            (
                "known_hosts",
                vec![
                    json!({ "hostnames": seal("10.0.0.1,[srv]:2222"), "key": seal("ssh-ed25519 AAAA\n") }),
                    json!({ "hostnames": seal("x\ny"), "key": seal("ssh-ed25519 BBBB") }),
                ],
            ),
        ]
    }

    #[test]
    fn hosts_come_with_their_group_port_and_credential() {
        let found = load(&sample(), KEY).expect("read");
        let names: Vec<_> = found.hosts.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(names, ["srv.exemplo", "Loja"]);

        let shop = &found.hosts[1];
        assert_eq!(shop.group, ["Clientes", "Marke"]);
        assert_eq!((shop.host.as_str(), shop.port), ("10.0.0.1", 2222));
        assert_eq!(shop.username, "maria");
        assert_eq!(shop.password.as_ref().expect("password").expose(), "senha");
        let other = &found.hosts[0];
        assert!(other.group.is_empty());
        assert_eq!((other.port, other.username.as_str()), (22, "joão"));
        assert!(other.password.is_none(), "a chave fica no lugar da senha");
        assert_eq!(found.dropped_passwords, 1);

        let key = &found.keys[&other.key.expect("key")];
        assert_eq!(key.name, "Pessoal");
        assert_eq!(key.passphrase.as_ref().expect("phrase").expose(), "frase");
        let trusted: Vec<_> = found
            .trusted
            .iter()
            .map(|t| (t.host.as_str(), t.port))
            .collect();
        assert_eq!(trusted, [("10.0.0.1", 22), ("srv", 2222)]);
        assert_eq!(found.unreadable, 1, "the line with a break does not get in");
    }

    #[test]
    fn a_lost_identity_is_found_through_the_links() {
        let mut data = sample();
        let reference = |id: u32| json!({ "local_id": id, "id": id + 100 });
        let table = |data: &mut Vec<(&str, Vec<Value>)>, name: &str| {
            data.iter()
                .position(|(table, _)| *table == name)
                .expect(name)
        };
        let configs = table(&mut data, "ssh_configs");
        data[configs].1[0]["identity"] = reference(99);
        let link = |config: u32, identity: u32| json!({ "ssh_config": reference(config), "identity": reference(identity) });
        // The one with a key is worth more than the one with only a password, in any order.
        data.push(("ssh_config_identities", vec![link(1, 1), link(1, 2)]));
        let found = load(&data, KEY).expect("read");
        let shop = found.hosts.iter().find(|host| host.name == "Loja");
        let shop = shop.expect("Shop");
        assert_eq!(shop.username, "joão");
        assert!(shop.key.is_some() && shop.password.is_none());
        assert_eq!(found.keys.values().next().expect("key").public_key, "");
        let signed = "ssh-ed25519-cert-v01@openssh.com AAAA";
        data.push((
            "ssh_certificates",
            vec![json!({ "ssh_key": reference(1), "certificate": seal(signed) })],
        ));
        // The link does not replace the identity that exists and works.
        data[configs].1[0]["identity"] = reference(1);
        let found = load(&data, KEY).expect("read");
        let shop = found.hosts.iter().find(|host| host.name == "Loja");
        assert_eq!(shop.expect("Shop").username, "maria");
        let key = found.keys.values().next().expect("key");
        assert_eq!(key.public_key, signed);
    }

    #[test]
    fn a_wrong_key_brings_nothing_and_counts_everything() {
        let found = load(&sample(), [8; 32]).expect("read");
        assert!(found.hosts.is_empty() && found.keys.is_empty() && found.trusted.is_empty());
        assert!(found.unreadable >= 5);
        assert!(load(&[("outra_coisa", vec![json!({})])], KEY).is_err());
    }
}
