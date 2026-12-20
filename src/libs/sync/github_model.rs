//! GitHub API responses and the decisions that do not depend on the network.

use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use http::HeaderMap;
use serde::Deserialize;

use crate::constants::GITHUB_DEFAULT_REPOSITORY_NAME;

#[derive(Debug, Deserialize)]
pub(crate) struct InstallationList {
    #[serde(default)]
    pub(crate) installations: Vec<Installation>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Installation {
    pub(crate) id: u64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RepositoryList {
    #[serde(default)]
    pub(crate) total_count: usize,
    #[serde(default)]
    pub(crate) repositories: Vec<RepositoryInfo>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RepositoryInfo {
    pub(crate) name: String,
    pub(crate) full_name: String,
    #[serde(default)]
    pub(crate) private: bool,
    #[serde(default)]
    pub(crate) default_branch: Option<String>,
    pub(crate) owner: Owner,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Owner {
    pub(crate) login: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Tree {
    #[serde(default)]
    pub(crate) tree: Vec<TreeEntry>,
    #[serde(default)]
    pub(crate) truncated: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TreeEntry {
    pub(crate) path: String,
    /// `blob` for a file, `tree` for a directory.
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) sha: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ContentWrite {
    pub(crate) content: Option<ContentInfo>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ContentInfo {
    pub(crate) sha: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Blob {
    pub(crate) content: String,
    pub(crate) encoding: String,
}

/// Repository that holds the vaults, already resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Repository {
    pub(crate) owner: String,
    pub(crate) name: String,
    pub(crate) branch: String,
}

impl Repository {
    pub(crate) fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    fn base(&self) -> String {
        format!(
            "/repos/{}/{}",
            urlencoding::encode(&self.owner),
            urlencoding::encode(&self.name)
        )
    }

    pub(crate) fn tree_route(&self, reference: &str) -> String {
        format!("{}/git/trees/{}", self.base(), reference)
    }

    pub(crate) fn blob_route(&self, sha: &str) -> String {
        format!("{}/git/blobs/{}", self.base(), urlencoding::encode(sha))
    }

    pub(crate) fn content_route(&self, folder: &str, name: &str) -> String {
        format!(
            "{}/contents/{}/{}",
            self.base(),
            urlencoding::encode(folder),
            urlencoding::encode(name)
        )
    }
}

/// Chooses the repository among those the application's installation granted.
///
/// The application only sees what the user chose at installation, so the
/// list normally has one item. With more than one, what the vault stored
/// as preferred wins and, failing that, the one with the suggested name; guessing among several
/// would publish the vault in a repository the user did not point to.
pub(crate) fn select_repository(
    granted: Vec<RepositoryInfo>,
    preferred: Option<&str>,
) -> Result<Repository> {
    if granted.is_empty() {
        return Err(anyhow!(
            "The OpenPtl app does not have access to any repository. Install it on GitHub, choosing the vault repository."
        ));
    }

    let chosen = match preferred.map(str::trim).filter(|name| !name.is_empty()) {
        Some(wanted) => granted
            .iter()
            .find(|repo| repo.full_name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                anyhow!(
                    "The OpenPtl app does not have access to the repository {wanted}. Review the installation on GitHub."
                )
            })?,
        None if granted.len() == 1 => &granted[0],
        None => {
            let mut suggested = granted
                .iter()
                .filter(|repo| repo.name.eq_ignore_ascii_case(GITHUB_DEFAULT_REPOSITORY_NAME));
            match (suggested.next(), suggested.next()) {
                (Some(only), None) => only,
                _ => {
                    return Err(anyhow!(
                        "The OpenPtl installation grants more than one repository. Choose which one holds the vault."
                    ))
                }
            }
        }
    };

    // The remote header carries the salt and the wrapped key: in a public
    // repository anyone could test passwords against it, with no limit.
    if !chosen.private {
        return Err(anyhow!(
            "The repository {} is public. The vault is only sent to a private repository.",
            chosen.full_name
        ));
    }

    let branch = chosen
        .default_branch
        .clone()
        .filter(|branch| !branch.trim().is_empty())
        .ok_or_else(|| anyhow!("GitHub did not report the default branch of the repository"))?;

    Ok(Repository {
        owner: chosen.owner.login.clone(),
        name: chosen.name.clone(),
        branch,
    })
}

/// Bytes of a blob. GitHub breaks the base64 into lines.
pub(crate) fn decode_blob(blob: &Blob) -> Result<Vec<u8>> {
    if blob.encoding != "base64" {
        return Err(anyhow!(
            "GitHub returned the file in an unexpected encoding"
        ));
    }
    let compact: String = blob
        .content
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    STANDARD
        .decode(compact)
        .context("Invalid file content from GitHub")
}

pub(crate) fn encode_content(content: &[u8]) -> String {
    STANDARD.encode(content)
}

/// What to do with an error response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    No,
    /// Transient failure or write race: try again right away.
    Soon(Duration),
    /// Rate limit: only helps after this time.
    RateLimited(Duration),
}

fn header_number(headers: Option<&HeaderMap>, name: &str) -> Option<u64> {
    headers?.get(name)?.to_str().ok()?.trim().parse().ok()
}

/// Decides the wait from the response's status and headers.
///
/// GitHub signals a limit with 429 or with 403; a plain 403, of permission,
/// does not improve by waiting and must not enter the loop.
pub(crate) fn retry_for(
    status: u16,
    headers: Option<&HeaderMap>,
    message: &str,
    now_epoch: u64,
    attempt: u32,
) -> Retry {
    let backoff = Duration::from_millis(300 * 2u64.pow(attempt.min(5)));
    match status {
        // Two uploads on the same branch: the second loses the race and repeats.
        409 | 502 | 503 | 504 => Retry::Soon(backoff),
        403 | 429 => {
            let retry_after = header_number(headers, "retry-after");
            let exhausted = header_number(headers, "x-ratelimit-remaining") == Some(0);
            let named = message.to_ascii_lowercase().contains("rate limit");
            if status == 403 && retry_after.is_none() && !exhausted && !named {
                return Retry::No;
            }

            let wait = retry_after
                .or_else(|| {
                    header_number(headers, "x-ratelimit-reset")
                        .map(|reset| reset.saturating_sub(now_epoch) + 1)
                })
                .unwrap_or(30);
            Retry::RateLimited(Duration::from_secs(wait))
        }
        _ => Retry::No,
    }
}
