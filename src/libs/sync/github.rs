//! O GitHub como destino da sincronização, pela API de conteúdo.
//!
//! Um repositório privado guarda um diretório por cofre, com o mesmo layout da
//! pasta do Drive. Cada arquivo criado vira um commit feito pela API: não há
//! `git` local nem clone para manter. Arquivos só são criados ou apagados,
//! nunca atualizados, então não existe SHA para disputar.
//!
//! O id de um arquivo é o SHA do blob: sai do conteúdo, não do nome, e é o
//! que o endpoint de blob pede para baixar. A listagem usa a API de árvores,
//! porque a de conteúdo corta um diretório em mil itens e um arquivo em 1 MB.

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
    /// Abre o repositório do cofre com um token de usuário já válido.
    ///
    /// `preferred` é o `dono/nome` que o cofre guardou; sem ele, vale o único
    /// repositório que a instalação do aplicativo liberou.
    pub(crate) async fn connect(access_token: &str, preferred: Option<&str>) -> Result<Self> {
        Self::connect_to(build_client(access_token, None)?, preferred).await
    }

    pub(crate) async fn connect_to(api: Octocrab, preferred: Option<&str>) -> Result<Self> {
        let mut granted = granted_repositories(&api).await?;
        let unchosen = preferred.map(str::trim).unwrap_or_default().is_empty();
        // Sem escolha gravada e sem nenhum `openptl-vault` liberado, o cofre
        // ainda não tem casa: cria. Com "All repositories" a instalação libera
        // dezenas de repositórios, e nenhum deles é do cofre.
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
                    "Criei o repositório privado {GITHUB_DEFAULT_REPOSITORY_NAME}, mas o app OpenPtl ainda não tem acesso a ele. Acrescente-o à instalação do app no GitHub e conecte de novo."
                ));
            }
        }
        let repo = select_repository(granted, preferred)?;
        Ok(Self { api, repo })
    }

    /// `dono/nome` do repositório em uso.
    pub(crate) fn repository(&self) -> String {
        self.repo.full_name()
    }

    /// Uma árvore do repositório. `None` quando ela não existe: repositório
    /// ainda sem commit responde 409, e ramo ausente, 404.
    async fn tree(&self, reference: &str) -> Result<Option<Tree>> {
        let route = self.repo.tree_route(reference);
        match call(|| self.api.get::<Tree, _, ()>(&route, None)).await {
            // Perder itens em silêncio seria perder alterações em silêncio.
            Ok(tree) if tree.truncated => Err(anyhow!(
                "O GitHub cortou a listagem do repositório do cofre. Recrie o repositório para voltar a sincronizar."
            )),
            Ok(tree) => Ok(Some(tree)),
            Err(error) if matches!(status_of(&error), Some(404 | 409)) => Ok(None),
            Err(error) => Err(explain(error, "listar arquivos")),
        }
    }

    /// Diretório de um cofre, achado pela raiz do ramo padrão.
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

    /// Arquivo que já existe com este nome, se houver.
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
    /// Diretório do cofre na raiz do repositório.
    ///
    /// No git um diretório existe enquanto tiver arquivo, então "criar" não
    /// faz chamada nenhuma: o primeiro arquivo enviado o cria.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>> {
        // O id vira trecho de caminho: só um UUID passa.
        if Uuid::parse_str(vault_id).is_err() {
            return Err(anyhow!("Cofre sem identificador para a pasta remota"));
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
                "Arquivo grande demais para enviar ao GitHub pela API de conteúdo"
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
                    .ok_or_else(|| anyhow!("O GitHub não confirmou o arquivo criado"))?;
                Ok(RemoteFile {
                    id: info.sha,
                    name: name.to_string(),
                })
            }
            // 422 é "já existe um arquivo neste caminho": o envio anterior
            // chegou e só a resposta se perdeu. O nome de um lote é o id
            // dele, gerado uma vez, então o que está lá é este mesmo lote;
            // devolver erro deixaria o lote preso na fila para sempre.
            Err(error) if status_of(&error) == Some(422) => {
                match self.existing(folder, name).await? {
                    Some(file) => Ok(file),
                    None => Err(explain(error, "enviar arquivo")),
                }
            }
            Err(error) => Err(explain(error, "enviar arquivo")),
        }
    }

    /// Pelo endpoint de blob, que entrega até 100 MB; o de conteúdo corta em
    /// 1 MB.
    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>> {
        let route = self.repo.blob_route(&file.id);
        let blob = call(|| self.api.get::<Blob, _, ()>(&route, None))
            .await
            .map_err(|error| explain(error, "baixar arquivo"))?;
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
            // Outro aparelho apagou primeiro: o resultado é o mesmo.
            Err(error) if status_of(&error) == Some(404) => Ok(()),
            Err(error) => Err(explain(error, "remover arquivo")),
        }
    }

    /// Nada a fazer: o diretório some com o último arquivo.
    async fn delete_folder(&self, _folder: &str) -> Result<()> {
        Ok(())
    }

    /// Cada diretório da raiz cujo nome é um UUID é um cofre.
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

/// Cliente da API com o token de usuário. `base_uri` só muda nos testes.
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
            .map_err(|_| anyhow!("Endereço da API do GitHub inválido"))?;
    }
    // O erro de montagem não é repassado: ele não pode carregar a credencial
    // para uma mensagem.
    builder
        .build()
        .map_err(|_| anyhow!("Falha ao preparar o cliente do GitHub"))
}

#[derive(Serialize)]
struct NewRepository<'a> {
    name: &'a str,
    description: &'a str,
    private: bool,
    /// Cria o ramo padrão com um commit inicial: sem ele o repositório não
    /// tem árvore e a primeira listagem responde 409.
    auto_init: bool,
}

/// Cria na conta do usuário o repositório privado do cofre.
///
/// Só é chamado quando a instalação não libera nenhum repositório e o cofre
/// ainda não escolheu um. Exige a permissão `Administration: write` no app.
/// Um 422 é o nome já ocupado: o repositório existe mas não foi liberado.
async fn create_vault_repository(api: &Octocrab) -> Result<RepositoryInfo> {
    let body = NewRepository {
        name: GITHUB_DEFAULT_REPOSITORY_NAME,
        description: "Cofre cifrado do OpenPtl",
        private: true,
        auto_init: true,
    };
    match call(|| api.post::<_, RepositoryInfo>("/user/repos", Some(&body))).await {
        Ok(created) => Ok(created),
        Err(error) if status_of(&error) == Some(422) => Err(anyhow!(
            "Já existe um repositório {GITHUB_DEFAULT_REPOSITORY_NAME}, mas o app OpenPtl não tem acesso a ele. Acrescente-o à instalação do app no GitHub."
        )),
        Err(error) => Err(explain(error, "criar o repositório do cofre")),
    }
}

/// Repositórios que o usuário liberou ao instalar o aplicativo.
///
/// Um token de usuário de GitHub App só lista as instalações do próprio
/// aplicativo, e dentro delas só o que foi escolhido na instalação.
async fn granted_repositories(api: &Octocrab) -> Result<Vec<RepositoryInfo>> {
    let route = format!("/user/installations?per_page={PAGE_SIZE}");
    let installations = call(|| api.get::<InstallationList, _, ()>(&route, None))
        .await
        .map_err(|error| explain(error, "consultar a instalação do aplicativo"))?;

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
                .map_err(|error| explain(error, "listar os repositórios liberados"))?;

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

/// Nome da conta dona do token, para a interface mostrar quem está conectado.
pub(crate) async fn account_login(access_token: &str) -> Result<String> {
    let api = build_client(access_token, None)?;
    call(|| api.get::<Account, _, ()>("/user", None))
        .await
        .map(|account| account.login)
        .map_err(|error| explain(error, "consultar a conta"))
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

/// Executa uma chamada, repetindo o que melhora com espera.
///
/// Um limite de requisições mais longo que o teto não é esperado: a chamada
/// falha e a rodada seguinte recomeça de onde parou.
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

/// Traduz um erro da API numa mensagem para o usuário.
///
/// Só o status e o texto que o GitHub devolveu entram na mensagem; o erro
/// original, que conhece a requisição, não é repassado.
fn explain(error: octocrab::Error, action: &str) -> anyhow::Error {
    let octocrab::Error::GitHub { source, .. } = &error else {
        return anyhow!("Falha ao {action} no GitHub: sem resposta do servidor");
    };
    let status = source.status_code.as_u16();
    if !matches!(retry_of(&error, 0), Retry::No | Retry::Soon(_)) {
        return anyhow!(
            "Limite de requisições do GitHub atingido. Tente de novo em alguns minutos."
        );
    }
    match status {
        401 => anyhow!("Sessão do GitHub expirada. Faça login novamente."),
        // Sem permissão o GitHub responde 404, não 403: dizer que o
        // repositório não existe mandaria o usuário procurar no lugar errado.
        403 | 404 => anyhow!(
            "O GitHub recusou o acesso ao repositório do cofre ao {action} ({status}). Revise a instalação do aplicativo OpenPtl: ele precisa de acesso a esse repositório, com permissão de conteúdo."
        ),
        _ => anyhow!(
            "Falha ao {action} no GitHub ({status}): {}",
            source.message
        ),
    }
}
