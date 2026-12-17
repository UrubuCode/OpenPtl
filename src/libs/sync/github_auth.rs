//! Login no GitHub pelo fluxo de dispositivo do GitHub App.
//!
//! O aplicativo pede um código, mostra-o ao usuário e consulta o GitHub até
//! ele confirmar em github.com/login/device. Só o `client_id`, que é público,
//! participa: não há `client_secret` nem servidor intermediário.
//!
//! O token de acesso dura horas e fica só em memória. O de renovação vai para
//! o keychain e é trocado a cada uso — o GitHub invalida o anterior.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::Deserialize;
use zeroize::Zeroizing;

use super::Reporter;
use crate::constants::{
    APP_KEYRING_SERVICE, GITHUB_APP_CLIENT_ID, GITHUB_APP_INSTALL_URL, GITHUB_AUTH_TIMEOUT,
    GITHUB_DEVICE_CODE_URL, GITHUB_DEVICE_DEFAULT_EXPIRY, GITHUB_DEVICE_DEFAULT_INTERVAL,
    GITHUB_DEVICE_MAX_NETWORK_FAILURES, GITHUB_DEVICE_SLOW_DOWN_STEP, GITHUB_TOKEN_REFRESH_MARGIN,
    GITHUB_TOKEN_URL, GITHUB_USER_AGENT, GITHUB_VERIFICATION_PREFIX, KEYRING_GITHUB_REFRESH_TOKEN,
    KEYRING_GITHUB_USER_LOGIN,
};
use crate::libs::cancel::CancelToken;
use crate::libs::models::{BackendMessage, SyncLoggedUser, SyncState};
use crate::libs::secret_store;

const LOGIN_REQUIRED: &str = "Sessão do GitHub ausente ou vencida. Faça login novamente.";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Onde o fluxo fala. Só os testes usam algo diferente do oficial.
pub(crate) struct Endpoints {
    pub(crate) client_id: String,
    pub(crate) device_code_url: String,
    pub(crate) token_url: String,
}

/// Valor de uma constante de configuração, se preenchida.
fn configured(value: &'static str) -> Option<&'static str> {
    Some(value.trim()).filter(|value| !value.is_empty())
}

impl Endpoints {
    /// Endpoints oficiais, ou a explicação de por que o login não existe
    /// ainda nesta versão.
    pub(crate) fn official() -> Result<Self> {
        Self::from_app(GITHUB_APP_CLIENT_ID, GITHUB_APP_INSTALL_URL)
    }

    pub(crate) fn from_app(client_id: &'static str, install_url: &'static str) -> Result<Self> {
        match (configured(client_id), configured(install_url)) {
            (Some(client_id), Some(_)) => Ok(Self {
                client_id: client_id.to_string(),
                device_code_url: GITHUB_DEVICE_CODE_URL.to_string(),
                token_url: GITHUB_TOKEN_URL.to_string(),
            }),
            _ => Err(anyhow!(
                "O login pelo GitHub ainda não está disponível nesta versão: o aplicativo OpenPtl do GitHub não foi registrado."
            )),
        }
    }
}

/// Página de instalação do aplicativo, quando ele já foi registrado.
pub fn install_url() -> Option<&'static str> {
    configured(GITHUB_APP_INSTALL_URL)
}

#[derive(Deserialize)]
pub(crate) struct DeviceCode {
    pub(crate) device_code: String,
    pub(crate) user_code: String,
    pub(crate) verification_uri: String,
    #[serde(default)]
    pub(crate) expires_in: Option<u64>,
    #[serde(default)]
    pub(crate) interval: Option<u64>,
}

/// Resposta do endpoint de token: ou os tokens, ou um erro com nome.
/// Sem `Debug` de propósito, para que nunca vá parar num log.
#[derive(Deserialize)]
pub(crate) struct TokenReply {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    interval: Option<u64>,
}

pub(crate) struct Tokens {
    pub(crate) access_token: Zeroizing<String>,
    pub(crate) expires_in: Option<Duration>,
    pub(crate) refresh_token: Option<Zeroizing<String>>,
}

/// O que uma consulta ao endpoint de token significa para a espera.
pub(crate) enum Poll {
    Granted(Tokens),
    Pending,
    /// O GitHub pediu consultas mais espaçadas, com o intervalo que ele quer.
    SlowDown(Option<u64>),
    Failed(String),
}

pub(crate) fn classify(reply: TokenReply) -> Poll {
    if let Some(access_token) = reply.access_token.filter(|token| !token.is_empty()) {
        return Poll::Granted(Tokens {
            access_token: Zeroizing::new(access_token),
            expires_in: reply.expires_in.map(Duration::from_secs),
            refresh_token: reply
                .refresh_token
                .filter(|token| !token.is_empty())
                .map(Zeroizing::new),
        });
    }

    let reason = match reply.error.as_deref().unwrap_or_default() {
        "authorization_pending" => return Poll::Pending,
        "slow_down" => return Poll::SlowDown(reply.interval),
        "expired_token" => "O código expirou antes da confirmação. Comece o login de novo.",
        "access_denied" => "O acesso foi negado no GitHub.",
        "device_flow_disabled" => "O fluxo de dispositivo está desligado no aplicativo do GitHub.",
        "incorrect_client_credentials" => "O GitHub não reconheceu o aplicativo OpenPtl.",
        "bad_refresh_token" => LOGIN_REQUIRED,
        // O nome do erro não é repetido: só os conhecidos viram texto.
        _ => "O GitHub recusou o login.",
    };
    Poll::Failed(reason.to_string())
}

/// Intervalo depois de um `slow_down`: cresce o passo da RFC e nunca fica
/// abaixo do que o GitHub pediu.
pub(crate) fn next_interval(current: Duration, requested: Option<u64>) -> Duration {
    let stepped = current + GITHUB_DEVICE_SLOW_DOWN_STEP;
    requested
        .map(Duration::from_secs)
        .map_or(stepped, |asked| asked.max(stepped))
}

/// Espera a confirmação do usuário. `None` quando o login foi cancelado.
///
/// A primeira consulta só acontece depois de um intervalo: consultar antes
/// rende um `slow_down` e uma espera maior.
pub(crate) async fn wait_for_grant<F, Fut>(
    cancel: &CancelToken,
    mut interval: Duration,
    expires_in: Duration,
    mut poll: F,
) -> Result<Option<Tokens>>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Poll>>,
{
    let deadline = Instant::now() + expires_in;
    let mut failures = 0;

    loop {
        tokio::select! {
            _ = tokio::time::sleep(interval) => {}
            _ = cancel.cancelled() => return Ok(None),
        }
        if Instant::now() >= deadline {
            return Err(anyhow!(
                "O código expirou antes da confirmação. Comece o login de novo."
            ));
        }

        match poll().await {
            Ok(Poll::Granted(tokens)) => return Ok(Some(tokens)),
            Ok(Poll::Pending) => failures = 0,
            Ok(Poll::SlowDown(requested)) => {
                failures = 0;
                interval = next_interval(interval, requested);
            }
            Ok(Poll::Failed(reason)) => return Err(anyhow!(reason)),
            // Uma queda de rede no meio da espera não derruba o login.
            Err(error) => {
                failures += 1;
                if failures >= GITHUB_DEVICE_MAX_NETWORK_FAILURES {
                    return Err(error);
                }
            }
        }
    }
}

fn http_client() -> Client {
    Client::builder()
        .timeout(GITHUB_AUTH_TIMEOUT)
        .user_agent(GITHUB_USER_AGENT)
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// POST de formulário pedindo JSON. O corpo de uma resposta de erro não é
/// repassado: neste endpoint ele pode trazer token.
async fn post_form<T: serde::de::DeserializeOwned>(
    client: &Client,
    url: &str,
    form: &[(&str, &str)],
    action: &str,
) -> Result<T> {
    let response = client
        .post(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .form(form)
        .send()
        .await
        .map_err(|_| anyhow!("Falha de rede ao {action} no GitHub"))?;

    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("O GitHub respondeu {status} ao {action}"));
    }
    response
        .json::<T>()
        .await
        .map_err(|_| anyhow!("Resposta inesperada do GitHub ao {action}"))
}

pub(crate) async fn request_device_code(
    client: &Client,
    endpoints: &Endpoints,
) -> Result<DeviceCode> {
    post_form(
        client,
        &endpoints.device_code_url,
        &[("client_id", endpoints.client_id.as_str())],
        "pedir o código de login",
    )
    .await
}

pub(crate) async fn poll_token(
    client: &Client,
    endpoints: &Endpoints,
    device_code: &str,
) -> Result<Poll> {
    let reply: TokenReply = post_form(
        client,
        &endpoints.token_url,
        &[
            ("client_id", endpoints.client_id.as_str()),
            ("device_code", device_code),
            ("grant_type", DEVICE_GRANT),
        ],
        "consultar o login",
    )
    .await?;
    Ok(classify(reply))
}

pub(crate) async fn exchange_refresh_token(
    client: &Client,
    endpoints: &Endpoints,
    refresh_token: &str,
) -> Result<Poll> {
    let reply: TokenReply = post_form(
        client,
        &endpoints.token_url,
        &[
            ("client_id", endpoints.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
        "renovar a sessão",
    )
    .await?;
    Ok(classify(reply))
}

struct Session {
    access_token: Zeroizing<String>,
    /// `None` quando o aplicativo foi registrado sem expiração de token.
    expires_at: Option<Instant>,
}

static SESSION: OnceLock<StdMutex<Option<Session>>> = OnceLock::new();
/// Uma renovação por vez: o token de renovação é de uso único, e duas trocas
/// simultâneas invalidariam uma à outra.
static REFRESH_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn session_slot() -> &'static StdMutex<Option<Session>> {
    SESSION.get_or_init(|| StdMutex::new(None))
}

fn cached_access_token() -> Option<String> {
    let guard = session_slot().lock().ok()?;
    let session = guard.as_ref()?;
    let fresh = session
        .expires_at
        .is_none_or(|at| Instant::now() + GITHUB_TOKEN_REFRESH_MARGIN < at);
    fresh.then(|| session.access_token.to_string())
}

/// Guarda os tokens: o de acesso em memória, o de renovação no keychain.
fn remember(tokens: Tokens) -> Result<String> {
    match &tokens.refresh_token {
        Some(refresh_token) => secret_store::set(
            APP_KEYRING_SERVICE,
            KEYRING_GITHUB_REFRESH_TOKEN,
            refresh_token,
        )
        .context("Falha ao salvar a sessão do GitHub no keychain")?,
        None => secret_store::delete(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN),
    }

    let access_token = tokens.access_token.to_string();
    if let Ok(mut slot) = session_slot().lock() {
        *slot = Some(Session {
            access_token: tokens.access_token,
            expires_at: tokens.expires_in.map(|life| Instant::now() + life),
        });
    }
    Ok(access_token)
}

/// Token de acesso válido, renovando se o guardado venceu.
pub(crate) async fn access_token() -> Result<String> {
    if let Some(token) = cached_access_token() {
        return Ok(token);
    }

    let endpoints = Endpoints::official()?;
    let _gate = REFRESH_GATE.lock().await;
    // Outra chamada pode ter renovado enquanto esta esperava a vez.
    if let Some(token) = cached_access_token() {
        return Ok(token);
    }

    let refresh_token = Zeroizing::new(
        secret_store::get(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN)
            .map_err(|_| anyhow!(LOGIN_REQUIRED))?,
    );
    match exchange_refresh_token(&http_client(), &endpoints, &refresh_token).await? {
        Poll::Granted(tokens) => remember(tokens),
        // O GitHub recusou o token de renovação: ele venceu ou foi revogado,
        // e guardá-lo só repetiria a recusa.
        Poll::Failed(_) => {
            clear_session();
            Err(anyhow!(LOGIN_REQUIRED))
        }
        Poll::Pending | Poll::SlowDown(_) => Err(anyhow!(LOGIN_REQUIRED)),
    }
}

/// Esquece a sessão do GitHub neste aparelho.
pub fn clear_session() {
    if let Ok(mut slot) = session_slot().lock() {
        *slot = None;
    }
    secret_store::delete(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN);
    secret_store::delete(APP_KEYRING_SERVICE, KEYRING_GITHUB_USER_LOGIN);
}

/// Conta do GitHub conectada, lida do keychain.
pub fn logged_user() -> Option<SyncLoggedUser> {
    let has_session = cached_access_token().is_some()
        || secret_store::get(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN).is_ok();
    if !has_session {
        return None;
    }
    let login = secret_store::get(APP_KEYRING_SERVICE, KEYRING_GITHUB_USER_LOGIN)
        .ok()
        .filter(|login| !login.trim().is_empty())
        .unwrap_or_else(|| "GitHub".to_string());
    Some(SyncLoggedUser {
        name: Some(login),
        email: None,
        picture_url: None,
    })
}

fn login_error(error: &anyhow::Error) -> SyncState {
    let mut params = HashMap::new();
    params.insert("reason".to_string(), error.to_string());
    SyncState::error(BackendMessage::with_params("sync_login_error", params))
}

/// Login completo: pede o código, publica-o para a interface, espera a
/// confirmação e guarda a sessão.
pub(crate) async fn device_login(cancel: &CancelToken, reporter: &Reporter) -> Result<SyncState> {
    let state = match run_device_login(cancel, reporter).await {
        Ok(Some(state)) => state,
        Ok(None) => super::cancelled_state(),
        // O erro sobe: virar só estado o escondia do diário e deixava na tela
        // a chave `sync_login_error`, sem o motivo.
        Err(error) => {
            reporter.status(login_error(&error));
            return Err(error);
        }
    };
    reporter.status(state.clone());
    Ok(state)
}

async fn run_device_login(cancel: &CancelToken, reporter: &Reporter) -> Result<Option<SyncState>> {
    let endpoints = Endpoints::official()?;
    let client = http_client();
    let code = request_device_code(&client, &endpoints).await?;

    // O endereço vem da resposta; só um do próprio GitHub é mostrado e aberto.
    if !code
        .verification_uri
        .starts_with(GITHUB_VERIFICATION_PREFIX)
    {
        return Err(anyhow!(
            "O GitHub devolveu um endereço de confirmação inesperado"
        ));
    }

    let mut params = HashMap::new();
    params.insert("code".to_string(), code.user_code.clone());
    params.insert("url".to_string(), code.verification_uri.clone());
    reporter.status(SyncState {
        connected: false,
        status: "running".to_string(),
        message: BackendMessage::with_params("sync_login_github_code", params),
        last_sync_at: None,
        pending_user_code: Some(code.user_code.clone()),
        verification_url: Some(code.verification_uri.clone()),
    });
    // Abrir o navegador é conveniência: o código e o endereço já estão na tela.
    let _ = super::open_login_url(&code.verification_uri);

    let interval = code
        .interval
        .map_or(GITHUB_DEVICE_DEFAULT_INTERVAL, Duration::from_secs);
    let expires_in = code
        .expires_in
        .map_or(GITHUB_DEVICE_DEFAULT_EXPIRY, Duration::from_secs);
    let device_code = Zeroizing::new(code.device_code);

    let granted = wait_for_grant(cancel, interval, expires_in, || {
        poll_token(&client, &endpoints, &device_code)
    })
    .await?;
    let Some(tokens) = granted else {
        return Ok(None);
    };
    let access_token = Zeroizing::new(remember(tokens)?);

    // O nome da conta é só para exibição: falhar aqui não desfaz o login.
    let message = match super::github::account_login(&access_token).await {
        Ok(login) => {
            let _ = secret_store::set(APP_KEYRING_SERVICE, KEYRING_GITHUB_USER_LOGIN, &login);
            let mut params = HashMap::new();
            params.insert("name".to_string(), login);
            params.insert("email".to_string(), String::new());
            BackendMessage::with_params("sync_login_connected_as", params)
        }
        Err(_) => BackendMessage::key("sync_login_connected"),
    };
    Ok(Some(SyncState::ok(message, None)))
}
