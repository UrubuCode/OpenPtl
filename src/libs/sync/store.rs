//! Remote storage of the vault, without knowing who is on the other side.
//!
//! Synchronization needs little: find the vault folder, list, create,
//! download and delete. Everything it knows about names and layout lives in
//! `remote.rs`; only the transport passes through here. That is what lets
//! Drive, GitHub and an in-memory storage, in the tests, serve the same round.

use anyhow::Result;
use async_trait::async_trait;

/// A file in the vault's remote folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteFile {
    /// Stable identifier given by the storage. It is what the local journal
    /// records as "already seen": the name is chosen by whoever writes to the
    /// folder, the id is not.
    pub(crate) id: String,
    pub(crate) name: String,
}

impl RemoteFile {
    pub(crate) fn file_name(&self) -> &str {
        &self.name
    }
}

/// What synchronization demands of a destination.
///
/// There is no update operation: remote objects are immutable, and creating is
/// the only write. A destination that only knew how to rewrite would not do.
#[async_trait]
pub(crate) trait RemoteStore: Send + Sync {
    /// Resolves the vault folder and returns the reference the other calls
    /// receive. `None` when it does not exist and it was not meant to be created.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>>;

    /// Every `.bin` file in the folder, without losing pages.
    async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>>;

    /// Creates the file already with its content: it can never exist empty.
    async fn create(&self, folder: &str, name: &str, content: Vec<u8>) -> Result<RemoteFile>;

    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>>;

    async fn delete(&self, folder: &str, file: &RemoteFile) -> Result<()>;

    /// Removes the vault folder after it has been emptied.
    async fn delete_folder(&self, folder: &str) -> Result<()>;

    /// Ids of the vaults that exist at this destination.
    async fn list_vaults(&self) -> Result<Vec<String>>;
}
