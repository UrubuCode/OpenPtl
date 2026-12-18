//! Pastas de conexões na fachada.

use anyhow::Result;

use super::Backend;
use crate::libs::groups::GroupTree;
use crate::libs::models::Group;

impl Backend {
    pub fn groups(&self) -> Result<GroupTree> {
        self.vault()?.group_tree()
    }

    /// Cria, renomeia ou muda de lugar.
    pub fn group_save(&self, group: Group) -> Result<Group> {
        self.vault()?.group_save(group)
    }

    /// O que está na pasta sobe um nível.
    pub fn group_delete(&self, id: &str) -> Result<()> {
        self.vault()?.group_delete(id)
    }

    /// Exclui todas as conexões e pastas.
    pub fn connections_clear(&self) -> Result<()> {
        self.vault()?.connections_clear()
    }

    pub fn connection_place(&self, connection_id: &str, group_id: &str) -> Result<()> {
        self.vault()?.connection_place(connection_id, group_id)
    }
}
