//! GitHub as the synchronization destination, through the contents API.
//!
//! A private repository holds one directory per vault, with the same layout as
//! the Drive folder. Each file created becomes a commit made through the API:
//! there is no local `git` and no clone to maintain. Files are only created or
//! deleted, never updated, so there is no SHA to fight over.
//!
//! A file's id is the blob SHA: it comes from the content, not from the name,
//! and it is what the blob endpoint asks for in order to download. Listing uses
//! the trees API, because the contents API cuts a directory at a thousand items
//! and a file at 1 MB.
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use octocrab::Octocrab;
use serde::Serialize;
use uuid::Uuid;

use super::github_model::{
    decode_blob, encode_content, retry_for, select_repository, Blob, ContentWrite,
    InstallationList, Repository, RepositoryInfo, RepositoryList, Retry, Tree,
};
use super::store::{RemoteFile, RemoteStore};
use crate::constants::{
    GITHUB_API_VERSION, GITHUB_COMMIT_MESSAGE, GITHUB_DEFAULT_REPOSITORY_NAME,
    GITHUB_MAX_OBJECT_BYTES, GITHUB_RATE_LIMIT_MAX_WAIT, GITHUB_REQUEST_ATTEMPTS,
    GITHUB_USER_AGENT, STORAGE_FILE_EXTENSION,
};

const PAGE_SIZE: usize = 100;

pub(crate) struct GitHubStore {
    api: Octocrab,
    repo: Repository,
}

#[derive(Serialize)]
struct WriteBody<'a> {
    message: &'a str,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<&'a str>,
}

impl GitHubStore {
    /// Opens the vault's repository with a user token that is already valid.
    ///
    /// `preferred` is the `owner/name` the vault stored; without it, the only
    /// repository the application's installation granted is used.
    pub(crate) async fn connect(access_token: &str, preferred: Option<&str>) -> Result<Self> {
        Self::connect_to(build_client(access_token, None)?, preferred).await
    }

    pub(crate) async fn connect_to(api: Octocrab, preferred: Option<&str>) -> Result<Self> {
        let mut granted = granted_repositories(&api).await?;
        let unchosen = preferred.map(str::trim).unwrap_or_default().is_empty();
        // With no stored choice and no `openptl-vault` granted, the vault
        // has no home yet: create one. With "All repositories" the installation grants
        // dozens of repositories, and none of them is the vault's.
        let has_vault_repository = |granted: &[RepositoryInfo]| {
            granted.iter().any(|repo| {
                repo.name
                    .eq_ignore_ascii_case(GITHUB_DEFAULT_REPOSITORY_NAME)
            })
        };
        if unchosen && !has_vault_repository(&granted) {
            create_vault_repository(&api).await?;
            granted = granted_repositories(&api).await?;
            if !has_vault_repository(&granted) {
                return Err(anyhow!(
                    "I created the private repository {GITHUB_DEFAULT_REPOSITORY_NAME}, but the OpenPtl app does not have access to it yet. Add it to the app installation on GitHub and connect again."
                ));
            }
        }
        let repo = select_repository(granted, preferred)?;
        Ok(Self { api, repo })
    }

    /// `owner/name` of the repository in use.
    pub(crate) fn repository(&self) -> String {
        self.repo.full_name()
    }

    /// A tree of the repository. `None` when it does not exist: a repository
    /// with no commit yet answers 409, and a missing branch, 404.
    async fn tree(&self, reference: &str) -> Result<Option<Tree>> {
        let route = self.repo.tree_route(reference);
        match call(|| self.api.get::<Tree, _, ()>(&route, None)).await {
            // Losing items silently would be losing changes silently.
            Ok(tree) if tree.truncated => Err(anyhow!(
                "GitHub cut off the listing of the vault repository. Recreate the repository to resume synchronizing."
            )),
            Ok(tree) => Ok(Some(tree)),
            Err(error) if matches!(status_of(&error), Some(404 | 409)) => Ok(None),
            Err(error) => Err(explain(error, "list files")),
        }
    }

    /// A vault's directory, found from the root of the default branch.
    async fn vault_tree(&self, vault_id: &str) -> Result<Option<Tree>> {
        let Some(root) = self.tree(&self.repo.branch).await? else {
            return Ok(None);
        };
        let Some(entry) = root
            .tree
            .iter()
            .find(|entry| entry.kind == "tree" && entry.path == vault_id)
        else {
            return Ok(None);
        };
        self.tree(&entry.sha).await
    }

    /// File that already exists with this name, if any.
    async fn existing(&self, folder: &str, name: &str) -> Result<Option<RemoteFile>> {
        Ok(self
            .list(folder)
            .await?
            .into_iter()
            .find(|file| file.name == name))
    }
}

#[async_trait]
impl RemoteStore for GitHubStore {
    /// The vault's directory at the root of the repository.
    ///
    /// In git a directory exists as long as it has a file, so "creating" makes no
    /// call at all: the first file uploaded creates it.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>> {
        // The id becomes a path segment: only a UUID passes.
        if Uuid::parse_str(vault_id).is_err() {
            return Err(anyhow!("Vault without an identifier for the remote folder"));
        }
        if create_if_missing || self.vault_tree(vault_id).await?.is_some() {
            return Ok(Some(vault_id.to_string()));
        }
        Ok(None)
    }

    async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>> {
        let Some(tree) = self.vault_tree(folder).await? else {
            return Ok(Vec::new());
        };
        let suffix = format!(".{STORAGE_FILE_EXTENSION}");
        Ok(tree
            .tree
            .into_iter()
            .filter(|entry| {
                entry.kind == "blob" && entry.path.to_ascii_lowercase().ends_with(&suffix)
            })
            .map(|entry| RemoteFile {
                id: entry.sha,
                name: entry.path,
            })
            .collect())
    }

    async fn create(&self, folder: &str, name: &str, content: Vec<u8>) -> Result<RemoteFile> {
        if content.len() > GITHUB_MAX_OBJECT_BYTES {
            return Err(anyhow!(
                "File too large to upload to GitHub through the contents API"
            ));
        }

        let route = self.repo.content_route(folder, name);
        let body = WriteBody {
            message: GITHUB_COMMIT_MESSAGE,
            branch: &self.repo.branch,
            content: Some(encode_content(&content)),
            sha: None,
        };

        match call(|| self.api.put::<ContentWrite, _, _>(&route, Some(&body))).await {
            Ok(written) => {
                let info = written
                    .content
                    .ok_or_else(|| anyhow!("GitHub did not confirm the file created"))?;
                Ok(RemoteFile {
                    id: info.sha,
                    name: name.to_string(),
                })
            }
            // 422 is "a file already exists at this path": the previous upload
            // arrived and only the response was lost. A batch's name is its own id,
            // generated once, so what is there is this very batch;
            // returning an error would leave the batch stuck in the queue forever.
            Err(error) if status_of(&error) == Some(422) => {
                match self.existing(folder, name).await? {
                    Some(file) => Ok(file),
                    None => Err(explain(error, "upload a file")),
                }
            }
            Err(error) => Err(explain(error, "upload a file")),
        }
    }

    /// Through the blob endpoint, which delivers up to 100 MB; the contents one cuts at
    /// 1 MB.
    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>> {
        let route = self.repo.blob_route(&file.id);
        let blob = call(|| self.api.get::<Blob, _, ()>(&route, None))
            .await
            .map_err(|error| explain(error, "download a file"))?;
        decode_blob(&blob)
    }

    async fn delete(&self, folder: &str, file: &RemoteFile) -> Result<()> {
        let route = self.repo.content_route(folder, &file.name);
        let body = WriteBody {
            message: GITHUB_COMMIT_MESSAGE,
            branch: &self.repo.branch,
            content: None,
            sha: Some(&file.id),
        };

        match call(|| {
            self.api
                .delete::<serde_json::Value, _, _>(&route, Some(&body))
        })
        .await
        {
            Ok(_) => Ok(()),
            // Another device deleted first: the result is the same.
            Err(error) if status_of(&error) == Some(404) => Ok(()),
            Err(error) => Err(explain(error, "delete a file")),
        }
    }

    /// Nothing to do: the directory disappears with its last file.
    async fn delete_folder(&self, _folder: &str) -> Result<()> {
        Ok(())
    }

    /// Every directory at the root whose name is a UUID is a vault.
    async fn list_vaults(&self) -> Result<Vec<String>> {
        let Some(root) = self.tree(&self.repo.branch).await? else {
            return Ok(Vec::new());
        };
        Ok(root
            .tree
            .into_iter()
            .filter(|entry| entry.kind == "tree" && Uuid::parse_str(&entry.path).is_ok())
            .map(|entry| entry.path)
            .collect())
    }
}

/// API client with the user token. `base_uri` only changes in tests.
pub(crate) fn build_client(access_token: &str, base_uri: Option<&str>) -> Result<Octocrab> {
    let mut builder = Octocrab::builder()
        .user_access_token(access_token.to_string())
        .add_header(http::header::USER_AGENT, GITHUB_USER_AGENT.to_string())
        .add_header(
            http::HeaderName::from_static("x-github-api-version"),
            GITHUB_API_VERSION.to_string(),
        );
    if let Some(uri) = base_uri {
        builder = builder
            .base_uri(uri)
            .map_err(|_| anyhow!("Invalid GitHub API address"))?;
    }
    // The assembly error is not passed on: it must not carry the credential
    // into a message.
    builder
        .build()
        .map_err(|_| anyhow!("Failed to prepare the GitHub client"))
}

#[derive(Serialize)]
struct NewRepository<'a> {
    name: &'a str,
    description: &'a str,
    private: bool,
    /// Creates the default branch with an initial commit: without it the repository
    /// has no tree and the first listing answers 409.
    auto_init: bool,
}

/// Creates the vault's private repository in the user's account.
///
/// Only called when the installation grants no repository and the vault
/// has not chosen one yet. Requires the `Administration: write` permission on the app.
/// A 422 means the name is taken: the repository exists but was not granted.
async fn create_vault_repository(api: &Octocrab) -> Result<RepositoryInfo> {
    let body = NewRepository {
        name: GITHUB_DEFAULT_REPOSITORY_NAME,
        description: "Encrypted OpenPtl vault",
        private: true,
        auto_init: true,
    };
    match call(|| api.post::<_, RepositoryInfo>("/user/repos", Some(&body))).await {
        Ok(created) => Ok(created),
        Err(error) if status_of(&error) == Some(422) => Err(anyhow!(
            "A repository {GITHUB_DEFAULT_REPOSITORY_NAME} already exists, but the OpenPtl app does not have access to it. Add it to the app installation on GitHub."
        )),
        Err(error) => Err(explain(error, "create the vault repository")),
    }
}

/// Repositories the user granted when installing the application.
///
/// A GitHub App user token only lists the installations of the application
/// itself, and within them only what was chosen at installation.
async fn granted_repositories(api: &Octocrab) -> Result<Vec<RepositoryInfo>> {
    let route = format!("/user/installations?per_page={PAGE_SIZE}");
    let installations = call(|| api.get::<InstallationList, _, ()>(&route, None))
        .await
        .map_err(|error| explain(error, "query the app installation"))?;

    let mut granted = Vec::new();
    for installation in installations.installations {
        let mut page = 1;
        let mut read = 0;
        loop {
            let route = format!(
                "/user/installations/{}/repositories?per_page={PAGE_SIZE}&page={page}",
                installation.id
            );
            let list = call(|| api.get::<RepositoryList, _, ()>(&route, None))
                .await
                .map_err(|error| explain(error, "list the granted repositories"))?;

            let received = list.repositories.len();
            read += received;
            granted.extend(list.repositories);
            if received < PAGE_SIZE || read >= list.total_count {
                break;
            }
            page += 1;
        }
    }
    Ok(granted)
}

#[derive(serde::Deserialize)]
struct Account {
    login: String,
}

/// Name of the account that owns the token, so the interface shows who is connected.
pub(crate) async fn account_login(access_token: &str) -> Result<String> {
    let api = build_client(access_token, None)?;
    call(|| api.get::<Account, _, ()>("/user", None))
        .await
        .map(|account| account.login)
        .map_err(|error| explain(error, "query the account"))
}

fn status_of(error: &octocrab::Error) -> Option<u16> {
    match error {
        octocrab::Error::GitHub { source, .. } => Some(source.status_code.as_u16()),
        _ => None,
    }
}

fn retry_of(error: &octocrab::Error, attempt: u32) -> Retry {
    let octocrab::Error::GitHub { source, .. } = error else {
        return Retry::No;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    retry_for(
        source.status_code.as_u16(),
        source.headers.as_ref(),
        &source.message,
        now,
        attempt,
    )
}

/// Runs a call, repeating what improves with waiting.
///
/// A rate limit longer than the ceiling is not expected: the call
/// fails and the next round resumes from where it stopped.
async fn call<T, F, Fut>(mut request: F) -> octocrab::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = octocrab::Result<T>>,
{
    let mut attempt = 0;
    loop {
        let error = match request().await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        attempt += 1;
        let wait = match retry_of(&error, attempt) {
            Retry::Soon(wait) => wait,
            Retry::RateLimited(wait) if wait <= GITHUB_RATE_LIMIT_MAX_WAIT => wait,
            _ => return Err(error),
        };
        if attempt >= GITHUB_REQUEST_ATTEMPTS {
            return Err(error);
        }
        tokio::time::sleep(wait).await;
    }
}

/// Translates an API error into a message for the user.
///
/// Only the status and the text GitHub returned go into the message; the
/// original error, which knows the request, is not passed on.
fn explain(error: octocrab::Error, action: &str) -> anyhow::Error {
    let octocrab::Error::GitHub { source, .. } = &error else {
        return anyhow!("Failed to {action} on GitHub: no answer from the server");
    };
    let status = source.status_code.as_u16();
    if !matches!(retry_of(&error, 0), Retry::No | Retry::Soon(_)) {
        return anyhow!("GitHub request limit reached. Try again in a few minutes.");
    }
    match status {
        401 => anyhow!("GitHub session expired. Log in again."),
        // Without permission GitHub answers 404, not 403: saying the
        // repository does not exist would send the user looking in the wrong place.
        403 | 404 => anyhow!(
            "GitHub refused access to the vault repository while trying to {action} ({status}). Review the installation of the OpenPtl app: it needs access to that repository, with contents permission."
        ),
        _ => anyhow!(
            "Failed to {action} on GitHub ({status}): {}",
            source.message
        ),
    }
}
