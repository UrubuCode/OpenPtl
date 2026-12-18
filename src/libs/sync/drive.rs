use super::*;

/// Driver do Google Drive.
///
/// Não conhece nenhum nome de arquivo do domínio: criar, listar, baixar e
/// remover, só. O layout remoto vive em `remote.rs`, o que mantém a regra de
/// negócio fora do transporte — e permitiu trocar o esquema de arquivos fixos
/// pelo log de mutações sem tocar aqui.
pub(crate) async fn ensure_named_folder(
    client: &Client,
    access_token: &str,
    folder_name: &str,
    parent_id: &str,
    create_if_missing: bool,
) -> Result<Option<String>> {
    let query = format!(
        "name='{}' and mimeType='{}' and trashed=false and '{}' in parents",
        escape_drive_literal(folder_name),
        DRIVE_FOLDER_MIME_TYPE,
        escape_drive_literal(parent_id)
    );

    let response = client
        .get("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(access_token)
        .query(&[
            ("q", query.as_str()),
            ("spaces", "drive"),
            ("fields", "files(id,name,mimeType,modifiedTime)"),
            ("pageSize", "10"),
        ])
        .send()
        .await
        .context("Falha ao listar pastas no Google Drive")?;

    let list: DriveFileListResponse = read_json(response, "listar pasta").await?;
    if let Some(found) = list.files.into_iter().next() {
        return Ok(Some(found.id));
    }

    if !create_if_missing {
        return Ok(None);
    }

    let create_response = client
        .post("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(access_token)
        .query(&[("fields", "id,name,mimeType,modifiedTime")])
        .json(&serde_json::json!({
            "name": folder_name,
            "mimeType": DRIVE_FOLDER_MIME_TYPE,
            "parents": [parent_id],
        }))
        .send()
        .await
        .context("Falha ao criar pasta no Google Drive")?;

    let created: DriveFileMetadata = read_json(create_response, "criar pasta").await?;
    Ok(Some(created.id))
}

/// Lista a pasta inteira, seguindo a paginação.
///
/// A versão anterior pedia uma página de mil itens e ignorava o resto; com o
/// log de mutações a pasta cresce até a compactação, e perder a segunda página
/// significaria perder alterações em silêncio.
pub(crate) async fn list_drive_files(
    client: &Client,
    access_token: &str,
    folder_id: &str,
) -> Result<Vec<DriveFileMetadata>> {
    let query = format!(
        "trashed=false and '{}' in parents and mimeType!='{}'",
        escape_drive_literal(folder_id),
        DRIVE_FOLDER_MIME_TYPE
    );

    let mut out = Vec::new();
    let mut page_token: Option<String> = None;

    loop {
        let mut request = client
            .get("https://www.googleapis.com/drive/v3/files")
            .bearer_auth(access_token)
            .query(&[
                ("q", query.as_str()),
                ("spaces", "drive"),
                (
                    "fields",
                    "nextPageToken,files(id,name,mimeType,modifiedTime)",
                ),
                ("pageSize", "1000"),
            ]);
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token.as_str())]);
        }

        let response = request
            .send()
            .await
            .context("Falha ao listar arquivos no Google Drive")?;
        let list: DriveFileListResponse = read_json(response, "listar arquivos").await?;

        out.extend(
            list.files
                .into_iter()
                .filter(|item| item.has_storage_extension()),
        );

        match list.next_page_token {
            Some(token) if !token.is_empty() => page_token = Some(token),
            _ => break,
        }
    }

    Ok(out)
}

/// Cria um arquivo e envia o conteúdo numa tacada.
///
/// Objetos remotos são imutáveis, então criar é a única escrita que existe:
/// nunca reescrevemos um arquivo compartilhado, que é como dois aparelhos
/// perderiam alterações um do outro num Drive sem compare-and-swap.
/// Cria o arquivo e o conteúdo numa requisição só.
///
/// Antes eram duas: criar o metadado e depois um PATCH com os bytes. Outro
/// aparelho que listasse a pasta entre as duas baixava 0 bytes, caía em
/// "objeto remoto truncado" e marcava o arquivo como visto para sempre —
/// divergência permanente entre dois aparelhos honestos, sem atacante nenhum.
/// Uma queda no meio deixava um `.bin` vazio na pasta.
///
/// `uploadType=multipart` manda metadado e conteúdo juntos: o arquivo nunca
/// existe vazio.
pub(crate) async fn create_drive_object(
    client: &Client,
    access_token: &str,
    folder_id: &str,
    file_name: &str,
    content: Vec<u8>,
) -> Result<DriveFileMetadata> {
    let metadata = serde_json::json!({
        "name": file_name,
        "parents": [folder_id],
    });

    let form = reqwest::multipart::Form::new()
        .part(
            "metadata",
            reqwest::multipart::Part::text(metadata.to_string())
                .mime_str("application/json; charset=UTF-8")
                .context("Falha ao montar metadata do upload")?,
        )
        .part(
            "file",
            reqwest::multipart::Part::bytes(content)
                .mime_str("application/octet-stream")
                .context("Falha ao montar conteudo do upload")?,
        );

    let response = client
        .post("https://www.googleapis.com/upload/drive/v3/files")
        .bearer_auth(access_token)
        .query(&[
            ("uploadType", "multipart"),
            ("fields", "id,name,mimeType,modifiedTime"),
        ])
        .multipart(form)
        .send()
        .await
        .context("Falha ao enviar arquivo ao Drive")?;

    read_json(response, "criar arquivo").await
}

pub(crate) async fn create_drive_file(
    client: &Client,
    access_token: &str,
    folder_id: &str,
    file_name: &str,
) -> Result<DriveFileMetadata> {
    let response = client
        .post("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(access_token)
        .query(&[("fields", "id,name,mimeType,modifiedTime")])
        .json(&serde_json::json!({
            "name": file_name,
            "parents": [folder_id],
        }))
        .send()
        .await
        .context("Falha ao criar metadata de arquivo no Drive")?;

    read_json(response, "criar arquivo").await
}

pub(crate) async fn upload_file_bytes(
    client: &Client,
    access_token: &str,
    file_id: &str,
    content: Vec<u8>,
) -> Result<DriveFileMetadata> {
    let url = format!(
        "https://www.googleapis.com/upload/drive/v3/files/{}",
        file_id
    );

    let response = client
        .patch(url)
        .bearer_auth(access_token)
        .query(&[
            ("uploadType", "media"),
            ("fields", "id,name,mimeType,modifiedTime"),
        ])
        .header("Content-Type", "application/octet-stream")
        .body(content)
        .send()
        .await
        .context("Falha ao enviar arquivo para o Drive")?;

    read_json(response, "enviar arquivo").await
}

pub(crate) async fn download_file_bytes(
    client: &Client,
    access_token: &str,
    file_id: &str,
) -> Result<Vec<u8>> {
    let url = format!("https://www.googleapis.com/drive/v3/files/{}", file_id);

    let response = client
        .get(url)
        .bearer_auth(access_token)
        .query(&[("alt", "media")])
        .send()
        .await
        .context("Falha ao baixar arquivo do Drive")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!("Falha no download do Drive ({}): {}", status, body));
    }

    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .context("Falha ao ler bytes de download")
}

pub(crate) async fn delete_drive_file(
    client: &Client,
    access_token: &str,
    file_id: &str,
) -> Result<()> {
    let url = format!("https://www.googleapis.com/drive/v3/files/{}", file_id);
    let response = client
        .delete(url)
        .bearer_auth(access_token)
        .send()
        .await
        .context("Falha ao remover arquivo no Drive")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Falha ao remover arquivo no Drive ({}): {}",
            status,
            body
        ));
    }

    Ok(())
}

async fn read_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
    action: &str,
) -> Result<T> {
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Falha ao {} no Drive ({}): {}",
            action,
            status,
            body
        ));
    }

    response
        .json::<T>()
        .await
        .with_context(|| format!("Falha ao decodificar resposta de {action}"))
}

#[derive(Debug, Deserialize)]
pub(crate) struct DriveFileListResponse {
    #[serde(default)]
    pub(crate) files: Vec<DriveFileMetadata>,
    #[serde(rename = "nextPageToken", default)]
    pub(crate) next_page_token: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct DriveFileMetadata {
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    #[serde(rename = "mimeType")]
    pub(crate) mime_type: Option<String>,
    #[serde(rename = "modifiedTime")]
    pub(crate) modified_time: Option<String>,
}

impl DriveFileMetadata {
    pub(crate) fn file_name(&self) -> &str {
        self.name.as_deref().unwrap_or_default()
    }

    fn has_storage_extension(&self) -> bool {
        self.file_name()
            .to_ascii_lowercase()
            .ends_with(&format!(".{STORAGE_FILE_EXTENSION}"))
    }
}

/// Subpastas de um diretório do Drive.
///
/// `list_drive_files` exclui pastas de propósito, porque dentro do cofre só há
/// arquivos. Aqui é o contrário: a raiz `OpenPtl/` só tem pastas, uma por
/// cofre.
pub(crate) async fn list_drive_folders(
    client: &Client,
    access_token: &str,
    parent_id: &str,
) -> Result<Vec<DriveFileMetadata>> {
    let query = format!(
        "trashed=false and '{}' in parents and mimeType='{}'",
        escape_drive_literal(parent_id),
        DRIVE_FOLDER_MIME_TYPE
    );

    let response = client
        .get("https://www.googleapis.com/drive/v3/files")
        .bearer_auth(access_token)
        .query(&[
            ("q", query.as_str()),
            ("spaces", "drive"),
            ("fields", "files(id,name,mimeType,modifiedTime)"),
            ("pageSize", "100"),
        ])
        .send()
        .await
        .context("Falha ao listar cofres no Google Drive")?;

    let list: DriveFileListResponse = read_json(response, "listar cofres").await?;
    Ok(list.files)
}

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

/// Escapa um valor que entra entre aspas numa consulta do Drive.
///
/// A API usa uma linguagem de consulta própria, e `name='<valor>'` com o valor
/// interpolado direto deixa uma aspa simples fechar a string e o resto virar
/// sintaxe. Hoje os valores interpolados são UUIDs gerados aqui, então não há
/// como explorar — mas deixam de ser quando existirem cofres de origem remota,
/// e o lugar de consertar é antes disso, não depois.
fn escape_drive_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aspa simples no valor nao pode fechar a string da consulta.
    #[test]
    fn a_quote_cannot_escape_the_query_literal() {
        assert_eq!(escape_drive_literal("simples"), "simples");
        assert_eq!(
            escape_drive_literal("a' or name='b"),
            "a\\' or name=\\'b",
            "a aspa precisa sair escapada"
        );
        assert_eq!(escape_drive_literal("c:\\dir"), "c:\\\\dir");
    }
}
