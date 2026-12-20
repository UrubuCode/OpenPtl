use super::secret::SecretString;
use serde::{Deserialize, Serialize};

/// A passkey stored in the vault.
///
/// The on-disk format is positional: a new field goes into another `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Passkey {
    /// UUID. Its 16 bytes are the identifier the site keeps.
    pub id: String,
    /// Domain it belongs to, `example.com`.
    pub rp_id: String,
    pub rp_name: String,
    /// Account identifier, chosen by the site, in base64url.
    pub user_handle: String,
    pub username: String,
    pub display_name: String,
    /// P-256 private key, in base64url.
    pub secret: SecretString,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PasskeysBinPayload {
    pub version: u32,
    pub passkeys: Vec<Passkey>,
}
