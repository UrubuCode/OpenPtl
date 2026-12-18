use super::secret::SecretString;
use serde::{Deserialize, Serialize};

/// Uma chave de acesso guardada no cofre.
///
/// O formato em disco é posicional: campo novo vai para outro `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Passkey {
    /// UUID. Os 16 bytes dele são o identificador que o site guarda.
    pub id: String,
    /// Domínio a que pertence, `exemplo.com`.
    pub rp_id: String,
    pub rp_name: String,
    /// Identificador da conta, escolhido pelo site, em base64url.
    pub user_handle: String,
    pub username: String,
    pub display_name: String,
    /// Chave privada P-256, em base64url.
    pub secret: SecretString,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PasskeysBinPayload {
    pub version: u32,
    pub passkeys: Vec<Passkey>,
}
