use serde::{Deserialize, Serialize};

/// Quando perguntar ao usuário. A ordem define o formato binário de
/// `agent_access.bin`: variantes novas entram no fim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum AgentMode {
    /// A cada comando.
    #[default]
    Ask,
    /// Só ao conectar.
    Free,
}

/// Servidor que a IA pode ver.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentServer {
    pub connection_id: String,
    pub mode: AgentMode,
}

/// O que a IA pode neste aparelho. O formato em disco é posicional: campo novo
/// vai para outro `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AgentAccess {
    pub version: u32,
    pub enabled: bool,
    pub servers: Vec<AgentServer>,
}

impl AgentAccess {
    /// O modo do servidor, se ele está liberado e o uso por IA, ligado.
    pub fn mode_of(&self, connection_id: &str) -> Option<AgentMode> {
        let found = self
            .servers
            .iter()
            .find(|s| s.connection_id == connection_id);
        found.filter(|_| self.enabled).map(|server| server.mode)
    }
}
