use super::secret::SecretString;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A porta padrão vem da tabela de protocolos, que é onde cada protocolo
/// declara a sua. Um `22` solto aqui seria o segundo lugar a saber disso, e
/// o que esqueceria de mudar quando o RDP entrar com a 3389.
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

// A ordem dos discriminantes faz parte do formato em disco: `bincode` codifica
// variante de enum por índice posicional, não por nome. Acrescentar variante no
// meio desloca o índice das seguintes e torna ilegível todo cofre já gravado.
// Variante nova vai no fim, sempre.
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

    /// Remove repetição e garante que todo perfil tenha ao menos um protocolo.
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

/// `Debug` manual: o derivado imprimiria senha e chave privada.
///
/// A regra do projeto é que segredo não aparece em log, mensagem de erro nem
/// snapshot de interface. Com o `Debug` derivado, bastava alguém acrescentar um
/// `{:?}` num diagnóstico — ou um `#[derive(Debug)]` numa struct que contivesse
/// esta — para o segredo sair por ali, sem ninguém perceber na revisão.
impl std::fmt::Debug for ConnectionProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionProfile")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<oculto>"))
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "<oculto>"),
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
            .field("password", &self.password.as_ref().map(|_| "<oculto>"))
            .field(
                "private_key",
                &self.private_key.as_ref().map(|_| "<oculto>"),
            )
            .finish_non_exhaustive()
    }
}
