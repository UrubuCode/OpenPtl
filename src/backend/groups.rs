//! Connection folders on the facade.

use anyhow::Result;

use super::Backend;
use crate::libs::groups::GroupTree;
use crate::libs::models::Group;

impl Backend {
    pub fn groups(&self) -> Result<GroupTree> {
        self.vault()?.group_tree()
    }

    /// Creates, renames or moves.
    pub fn group_save(&self, group: Group) -> Result<Group> {
        self.vault()?.group_save(group)
    }

    /// What is in the folder moves up one level.
    pub fn group_delete(&self, id: &str) -> Result<()> {
        self.vault()?.group_delete(id)
    }

    /// Deletes every connection and folder.
    pub fn connections_clear(&self) -> Result<()> {
        self.vault()?.connections_clear()
    }

    pub fn connection_place(&self, connection_id: &str, group_id: &str) -> Result<()> {
        self.vault()?.connection_place(connection_id, group_id)
    }
}
