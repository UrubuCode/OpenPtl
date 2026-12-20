//! Drive behind the remote storage trait.

use super::store::RemoteFile;
use super::*;

/// Drive as the synchronization destination.
///
/// It carries the already renewed credential: whoever assembles the storage is
/// the one who knows where the token comes from.
pub(crate) struct DriveStore {
    client: Client,
    access_token: String,
}

impl DriveStore {
    pub(crate) fn with_token(access_token: String) -> Self {
        Self {
            client: Client::new(),
            access_token,
        }
    }

    /// The `OpenPtl/` folder at the root of Drive.
    async fn root_folder(&self, create_if_missing: bool) -> Result<Option<String>> {
        ensure_named_folder(
            &self.client,
            &self.access_token,
            DRIVE_ROOT_FOLDER_NAME,
            DRIVE_TOP_PARENT_ID,
            create_if_missing,
        )
        .await
    }
}

#[async_trait]
impl RemoteStore for DriveStore {
    /// The vault's remote folder: `OpenPtl/<vault-id>`.
    ///
    /// Each vault has its own folder for the same reason it has its own local
    /// directory — mixing the batches of two vaults would make one try to apply
    /// mutations that its key cannot even open. It is also where a company vault
    /// will fit later, pointing to a shared folder instead of this one.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>> {
        let Some(root_id) = self.root_folder(create_if_missing).await? else {
            return Ok(None);
        };

        if vault_id.trim().is_empty() {
            return Err(anyhow!("Vault without an identifier for the remote folder"));
        }

        ensure_named_folder(
            &self.client,
            &self.access_token,
            vault_id,
            &root_id,
            create_if_missing,
        )
        .await
    }

    async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>> {
        Ok(list_drive_files(&self.client, &self.access_token, folder)
            .await?
            .into_iter()
            .map(RemoteFile::from)
            .collect())
    }

    async fn create(&self, folder: &str, name: &str, content: Vec<u8>) -> Result<RemoteFile> {
        create_drive_object(&self.client, &self.access_token, folder, name, content)
            .await
            .map(RemoteFile::from)
    }

    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>> {
        download_file_bytes(&self.client, &self.access_token, &file.id).await
    }

    async fn delete(&self, _folder: &str, file: &RemoteFile) -> Result<()> {
        delete_drive_file(&self.client, &self.access_token, &file.id).await
    }

    async fn delete_folder(&self, folder: &str) -> Result<()> {
        delete_drive_file(&self.client, &self.access_token, folder).await
    }

    /// Vaults that exist in the `OpenPtl/` folder of Drive.
    ///
    /// Each subfolder is a vault, and its name is the `vault_id`. This is what a
    /// second device needs to adopt the SAME id: without the list, `create` drew a
    /// new id and synchronization became the backup of a single device.
    async fn list_vaults(&self) -> Result<Vec<String>> {
        let Some(root_id) = self.root_folder(false).await? else {
            return Ok(Vec::new());
        };

        Ok(
            list_drive_folders(&self.client, &self.access_token, &root_id)
                .await?
                .into_iter()
                .map(|folder| folder.file_name().to_string())
                .filter(|name| Uuid::parse_str(name).is_ok())
                .collect(),
        )
    }
}

impl From<DriveFileMetadata> for RemoteFile {
    fn from(meta: DriveFileMetadata) -> Self {
        Self {
            name: meta.file_name().to_string(),
            id: meta.id,
        }
    }
}
