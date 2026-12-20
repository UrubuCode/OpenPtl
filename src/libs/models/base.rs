use super::secret::SecretString;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The default port comes from the protocol table, which is where each
/// protocol declares its own. A bare `22` here would be the second place that
/// knows it, and the one that gets forgotten when RDP arrives with 3389.
fn default_ssh_port() -> u16 {
    crate::libs::protocols::default_port(ConnectionProtocol::Ssh)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct BackendMessage {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<HashMap<String, String>>,
}

impl BackendMessage {
    pub fn key(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            params: None,
        }
    }

    pub fn with_params(message: impl Into<String>, params: HashMap<String, String>) -> Self {
        Self {
            message: message.into(),
            params: Some(params),
        }
    }
}

impl From<&str> for BackendMessage {
    fn from(value: &str) -> Self {
        Self::key(value)
    }
}

impl From<String> for BackendMessage {
    fn from(value: String) -> Self {
        Self::key(value)
    }
}

impl From<&String> for BackendMessage {
    fn from(value: &String) -> Self {
        Self::key(value.clone())
    }
}

impl std::fmt::Display for BackendMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

fn default_connection_protocols() -> Vec<ConnectionProtocol> {
    vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp]
}

// The order of the discriminants is part of the on-disk format: `bincode`
// encodes an enum variant by positional index, not by name. Adding a variant
// in the middle shifts the index of the ones after it and makes every vault
// already written unreadable. A new variant always goes at the end.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionProtocol {
    #[default]
    Ssh, // 0
    Sftp, // 1
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub username: String,
    pub password: Option<SecretString>,
    pub private_key: Option<SecretString>,
    pub keychain_id: Option<String>,
    pub remote_path: Option<String>,
    #[serde(default = "default_connection_protocols")]
    pub protocols: Vec<ConnectionProtocol>,
}

impl ConnectionProfile {
    pub fn supports(&self, protocol: ConnectionProtocol) -> bool {
        self.protocols.contains(&protocol)
    }

    /// Removes repetition and guarantees every profile has at least one protocol.
    pub fn normalize_protocols(&mut self) {
        let mut ordered = Vec::new();
        for protocol in &self.protocols {
            if !ordered.contains(protocol) {
                ordered.push(protocol.clone());
            }
        }
        self.protocols = ordered;

        if self.protocols.is_empty() {
            self.protocols = default_connection_protocols();
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct KeychainEntry {
    pub id: String,
    pub name: String,
    #[serde(default = "default_keychain_entry_type")]
    pub entry_type: KeychainEntryType,
    pub password: Option<SecretString>,
    pub private_key: Option<SecretString>,
    pub public_key: Option<String>,
    pub passphrase: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeychainEntryType {
    #[default]
    Password,
    SshKey,
    Secret,
}

fn default_keychain_entry_type() -> KeychainEntryType {
    KeychainEntryType::Password
}

/// Manual `Debug`: the derived one would print the password and the private key.
///
/// The project rule is that a secret appears in no log, error message or
/// interface snapshot. With a derived `Debug`, all it took was someone adding
/// a `{:?}` to a diagnostic — or a `#[derive(Debug)]` on a struct holding
/// this one — for the secret to leak that way, with nobody noticing in review.
impl std::fmt::Debug for ConnectionProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionProfile")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<hidden>"))
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "<hidden>"),
            )
            .field("keychain_id", &self.keychain_id)
            .field("remote_path", &self.remote_path)
            .field("protocols", &self.protocols)
            .finish()
    }
}

impl std::fmt::Debug for KeychainEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeychainEntry")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("entry_type", &self.entry_type)
            .field("password", &self.password.as_ref().map(|_| "<hidden>"))
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "<hidden>"),
            )
            .finish_non_exhaustive()
    }
}
