//! O Drive atrás do trait de armazenamento remoto.

use super::store::RemoteFile;
use super::*;

/// O Drive como destino da sincronização.
///
/// Carrega a credencial já renovada: quem monta o armazenamento é quem sabe
/// de onde o token vem.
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

    /// Pasta `OpenPtl/` na raiz do Drive.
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
    /// Pasta remota do cofre: `OpenPtl/<vault-id>`.
    ///
    /// Cada cofre tem a própria pasta pelo mesmo motivo que tem o próprio
    /// diretório local — misturar os lotes de dois cofres faria um tentar
    /// aplicar mutações que a chave dele nem abre. É também onde um cofre de
    /// empresa vai se encaixar depois, apontando para uma pasta compartilhada
    /// em vez desta.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>> {
        let Some(root_id) = self.root_folder(create_if_missing).await? else {
            return Ok(None);
        };

        if vault_id.trim().is_empty() {
            return Err(anyhow!("Cofre sem identificador para a pasta remota"));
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

    /// Cofres que existem na pasta `OpenPtl/` do Drive.
    ///
    /// Cada subpasta é um cofre, e o nome dela é o `vault_id`. É isto que um
    /// segundo aparelho precisa para adotar o MESMO id: sem a lista, `create`
    /// sorteava um id novo e a sincronização virava backup de um aparelho só.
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
