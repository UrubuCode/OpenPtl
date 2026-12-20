use super::*;

/// Google Drive driver.
///
/// It knows no domain file name: create, list, download and delete, nothing
/// else. The remote layout lives in `remote.rs`, which keeps the business rule
/// out of the transport — and allowed replacing the fixed-file scheme with the
/// mutation log without touching this file.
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
        .context("Failed to list folders on Google Drive")?;

    let list: DriveFileListResponse = read_json(response, "list the folder").await?;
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
        .context("Failed to create a folder on Google Drive")?;

    let created: DriveFileMetadata = read_json(create_response, "create the folder").await?;
    Ok(Some(created.id))
}

/// Lists the whole folder, following pagination.
///
/// The previous version asked for one page of a thousand items and ignored the
/// rest; with the mutation log the folder grows until compaction, and losing
/// the second page would mean losing changes silently.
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
            .context("Failed to list files on Google Drive")?;
        let list: DriveFileListResponse = read_json(response, "list files").await?;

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

/// Creates a file and uploads the content in one go.
///
/// Remote objects are immutable, so creating is the only write that exists:
/// we never rewrite a shared file, which is how two devices would lose each
/// other's changes on a Drive with no compare-and-swap.
/// Creates the file and the content in a single request.
///
/// It used to be two: create the metadata, then a PATCH with the bytes. Another
/// device listing the folder between the two downloaded 0 bytes, fell into
/// "truncated remote object" and marked the file as seen forever —
/// permanent divergence between two honest devices, with no attacker at all.
/// A crash in the middle left an empty `.bin` in the folder.
///
/// `uploadType=multipart` sends metadata and content together: the file never
/// exists empty.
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
                .context("Failed to build the upload metadata")?,
        )
        .part(
            "file",
            reqwest::multipart::Part::bytes(content)
                .mime_str("application/octet-stream")
                .context("Failed to build the upload content")?,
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
        .context("Failed to upload the file to Drive")?;

    read_json(response, "create the file").await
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
        .context("Failed to create the file metadata on Drive")?;

    read_json(response, "create the file").await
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
        .context("Failed to upload the file to Drive")?;

    read_json(response, "upload the file").await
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
        .context("Failed to download the file from Drive")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!("Drive download failed ({}): {}", status, body));
    }

    response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .context("Failed to read the download bytes")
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
        .context("Failed to delete the file on Drive")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Failed to delete the file on Drive ({}): {}",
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
            "Failed to {} on Drive ({}): {}",
            action,
            status,
            body
        ));
    }

    response
        .json::<T>()
        .await
        .with_context(|| format!("Failed to decode the response of {action}"))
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

/// Subfolders of a Drive directory.
///
/// `list_drive_files` excludes folders on purpose, because inside the vault
/// there are only files. Here it is the opposite: the `OpenPtl/` root has only
/// folders, one per vault.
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
        .context("Failed to list vaults on Google Drive")?;

    let list: DriveFileListResponse = read_json(response, "list vaults").await?;
    Ok(list.files)
}

/// Escapes a value that goes between quotes in a Drive query.
///
/// The API uses its own query language, and `name='<value>'` with the value
/// interpolated directly lets a single quote close the string and the rest
/// become syntax. Today the interpolated values are UUIDs generated here, so
/// there is no way to exploit it — but that stops being true once vaults of
/// remote origin exist, and the place to fix it is before that, not after.
fn escape_drive_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A single quote in the value cannot close the query string.
    #[test]
    fn a_quote_cannot_escape_the_query_literal() {
        assert_eq!(escape_drive_literal("simples"), "simples");
        assert_eq!(
            escape_drive_literal("a' or name='b"),
            "a\\' or name=\\'b",
            "the quote must come out escaped"
        );
        assert_eq!(escape_drive_literal("c:\\dir"), "c:\\\\dir");
    }
}
