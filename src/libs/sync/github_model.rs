//! Respostas da API do GitHub e as decisões que não dependem de rede.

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
    /// `blob` para arquivo, `tree` para diretório.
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

/// Repositório que guarda os cofres, já resolvido.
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

/// Escolhe o repositório entre os que a instalação do aplicativo liberou.
///
/// O aplicativo só enxerga o que o usuário escolheu ao instalar, então a
/// lista normalmente tem um item. Com mais de um, vale o que o cofre guardou
/// como preferido e, na falta, o de nome sugerido; adivinhar entre vários
/// publicaria o cofre num repositório que o usuário não apontou.
pub(crate) fn select_repository(
    granted: Vec<RepositoryInfo>,
    preferred: Option<&str>,
) -> Result<Repository> {
    if granted.is_empty() {
        return Err(anyhow!(
            "O aplicativo OpenPtl não tem acesso a nenhum repositório. Instale-o no GitHub escolhendo o repositório do cofre."
        ));
    }

    let chosen = match preferred.map(str::trim).filter(|name| !name.is_empty()) {
        Some(wanted) => granted
            .iter()
            .find(|repo| repo.full_name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                anyhow!(
                    "O aplicativo OpenPtl não tem acesso ao repositório {wanted}. Revise a instalação no GitHub."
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
                        "A instalação do OpenPtl libera mais de um repositório. Escolha qual deles guarda o cofre."
                    ))
                }
            }
        }
    };

    // O cabeçalho remoto traz o salt e a chave embrulhada: num repositório
    // público qualquer um poderia testar senhas contra ele, sem limite.
    if !chosen.private {
        return Err(anyhow!(
            "O repositório {} é público. O cofre só é enviado para um repositório privado.",
            chosen.full_name
        ));
    }

    let branch = chosen
        .default_branch
        .clone()
        .filter(|branch| !branch.trim().is_empty())
        .ok_or_else(|| anyhow!("O GitHub não informou o ramo padrão do repositório"))?;

    Ok(Repository {
        owner: chosen.owner.login.clone(),
        name: chosen.name.clone(),
        branch,
    })
}

/// Bytes de um blob. O GitHub quebra o base64 em linhas.
pub(crate) fn decode_blob(blob: &Blob) -> Result<Vec<u8>> {
    if blob.encoding != "base64" {
        return Err(anyhow!(
            "O GitHub devolveu o arquivo numa codificação inesperada"
        ));
    }
    let compact: String = blob
        .content
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    STANDARD
        .decode(compact)
        .context("Conteúdo de arquivo inválido vindo do GitHub")
}

pub(crate) fn encode_content(content: &[u8]) -> String {
    STANDARD.encode(content)
}

/// O que fazer com uma resposta de erro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    No,
    /// Falha passageira ou disputa de escrita: tentar de novo logo.
    Soon(Duration),
    /// Limite de requisições: só adianta depois deste tempo.
    RateLimited(Duration),
}

fn header_number(headers: Option<&HeaderMap>, name: &str) -> Option<u64> {
    headers?.get(name)?.to_str().ok()?.trim().parse().ok()
}

/// Decide a espera a partir do status e dos cabeçalhos da resposta.
///
/// O GitHub sinaliza limite com 429 ou com 403; um 403 comum, de permissão,
/// não melhora esperando e não pode entrar no laço.
pub(crate) fn retry_for(
    status: u16,
    headers: Option<&HeaderMap>,
    message: &str,
    now_epoch: u64,
    attempt: u32,
) -> Retry {
    let backoff = Duration::from_millis(300 * 2u64.pow(attempt.min(5)));
    match status {
        // Dois envios no mesmo ramo: o segundo perde a corrida e repete.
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
