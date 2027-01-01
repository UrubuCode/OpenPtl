use serde::{Deserialize, Serialize};

/// When to ask the user. The order defines the binary format of
/// `agent_access.bin`: new variants go at the end.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum AgentMode {
    /// On every command.
    #[default]
    Ask,
    /// Only when connecting.
    Free,
}

/// A server the AI may see.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentServer {
    pub connection_id: String,
    pub mode: AgentMode,
}

/// What the AI may do on this device. The on-disk format is positional: a new
/// field goes into another `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AgentAccess {
    pub version: u32,
    pub enabled: bool,
    pub servers: Vec<AgentServer>,
}

impl AgentAccess {
    /// The server's mode, if it is released and AI use is switched on.
    #[cfg(test)]
    pub fn mode_of(&self, connection_id: &str) -> Option<AgentMode> {
        let found = self
            .servers
            .iter()
            .find(|s| s.connection_id == connection_id);
        found.filter(|_| self.enabled).map(|server| server.mode)
    }
}
