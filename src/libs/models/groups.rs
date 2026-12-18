use serde::{Deserialize, Serialize};

/// Uma pasta de conexões. Pode ficar dentro de outra.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Vazio na raiz.
    pub parent_id: String,
    pub created_at: i64,
}

/// Em que pasta está uma conexão. Sem registro, está na raiz.
///
/// Um registro por conexão, e não uma lista dentro da pasta: dois aparelhos que
/// movem conexões diferentes para a mesma pasta não se sobrescrevem.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Placement {
    /// O id da conexão.
    pub id: String,
    pub group_id: String,
}

/// Conteúdo de `groups.bin`. Arquivo próprio porque `ConnectionProfile` é
/// posicional: um campo a mais invalidaria os cofres que existem.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct GroupsBinPayload {
    pub version: u32,
    pub groups: Vec<Group>,
    pub places: Vec<Placement>,
}
