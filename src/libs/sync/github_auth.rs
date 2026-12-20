//! GitHub login through the GitHub App device flow.
//!
//! The application asks for a code, shows it to the user and polls GitHub until
//! they confirm at github.com/login/device. Only the `client_id`, which is public,
//! takes part: there is no `client_secret` and no intermediate server.
//!
//! The access token lasts hours and stays only in memory. The refresh one goes to
//! the keychain and is replaced on every use — GitHub invalidates the previous one.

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

const LOGIN_REQUIRED: &str = "GitHub session missing or expired. Log in again.";
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Where the flow talks. Only the tests use anything other than the official one.
pub(crate) struct Endpoints {
    pub(crate) client_id: String,
    pub(crate) device_code_url: String,
    pub(crate) token_url: String,
}

/// Value of a configuration constant, if filled in.
fn configured(value: &'static str) -> Option<&'static str> {
    Some(value.trim()).filter(|value| !value.is_empty())
}

impl Endpoints {
    /// Official endpoints, or the explanation of why login does not exist
    /// yet in this version.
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
                "GitHub login is not available in this version yet: the OpenPtl GitHub app was not registered."
            )),
        }
    }
}

/// Installation page of the application, when it has already been registered.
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

/// Response of the token endpoint: either the tokens, or a named error.
/// Without `Debug` on purpose, so it never ends up in a log.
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

/// What a query to the token endpoint means for the wait.
pub(crate) enum Poll {
    Granted(Tokens),
    Pending,
    /// GitHub asked for more spaced-out queries, with the interval it wants.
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
        "expired_token" => "The code expired before confirmation. Start the login again.",
        "access_denied" => "Access was denied on GitHub.",
        "device_flow_disabled" => "The device flow is turned off in the GitHub app.",
        "incorrect_client_credentials" => "GitHub did not recognize the OpenPtl app.",
        "bad_refresh_token" => LOGIN_REQUIRED,
        // The error name is not repeated: only the known ones become text.
        _ => "GitHub refused the login.",
    };
    Poll::Failed(reason.to_string())
}

/// Interval after a `slow_down`: the RFC's step grows and it never falls
/// below what GitHub asked for.
pub(crate) fn next_interval(current: Duration, requested: Option<u64>) -> Duration {
    let stepped = current + GITHUB_DEVICE_SLOW_DOWN_STEP;
    requested
        .map(Duration::from_secs)
        .map_or(stepped, |asked| asked.max(stepped))
}

/// Waits for the user's confirmation. `None` when the login was cancelled.
///
/// The first query only happens after one interval: querying earlier
/// earns a `slow_down` and a longer wait.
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
                "The code expired before confirmation. Start the login again."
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
            // A network drop in the middle of the wait does not bring the login down.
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

/// Form POST asking for JSON. The body of an error response is not
/// passed on: on this endpoint it may carry a token.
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
        .map_err(|_| anyhow!("Network failure while trying to {action} on GitHub"))?;

    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("GitHub answered {status} while trying to {action}"));
    }
    response
        .json::<T>()
        .await
        .map_err(|_| anyhow!("Unexpected response from GitHub while trying to {action}"))
}

pub(crate) async fn request_device_code(
    client: &Client,
    endpoints: &Endpoints,
) -> Result<DeviceCode> {
    post_form(
        client,
        &endpoints.device_code_url,
        &[("client_id", endpoints.client_id.as_str())],
        "request the login code",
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
        "poll the login",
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
        "renew the session",
    )
    .await?;
    Ok(classify(reply))
}

struct Session {
    access_token: Zeroizing<String>,
    /// `None` when the application was registered without token expiry.
    expires_at: Option<Instant>,
}

static SESSION: OnceLock<StdMutex<Option<Session>>> = OnceLock::new();
/// One renewal at a time: the refresh token is single-use, and two
/// simultaneous exchanges would invalidate each other.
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

/// Stores the tokens: the access one in memory, the refresh one in the keychain.
fn remember(tokens: Tokens) -> Result<String> {
    match &tokens.refresh_token {
        Some(refresh_token) => secret_store::set(
            APP_KEYRING_SERVICE,
            KEYRING_GITHUB_REFRESH_TOKEN,
            refresh_token,
        )
        .context("Failed to save the GitHub session in the keychain")?,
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

/// Valid access token, renewing it if the stored one expired.
pub(crate) async fn access_token() -> Result<String> {
    if let Some(token) = cached_access_token() {
        return Ok(token);
    }

    let endpoints = Endpoints::official()?;
    let _gate = REFRESH_GATE.lock().await;
    // Another call may have renewed while this one waited its turn.
    if let Some(token) = cached_access_token() {
        return Ok(token);
    }

    let refresh_token = Zeroizing::new(
        secret_store::get(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN)
            .map_err(|_| anyhow!(LOGIN_REQUIRED))?,
    );
    match exchange_refresh_token(&http_client(), &endpoints, &refresh_token).await? {
        Poll::Granted(tokens) => remember(tokens),
        // GitHub refused the refresh token: it expired or was revoked,
        // and storing it would only repeat the refusal.
        Poll::Failed(_) => {
            clear_session();
            Err(anyhow!(LOGIN_REQUIRED))
        }
        Poll::Pending | Poll::SlowDown(_) => Err(anyhow!(LOGIN_REQUIRED)),
    }
}

/// Forgets the GitHub session on this device.
pub fn clear_session() {
    if let Ok(mut slot) = session_slot().lock() {
        *slot = None;
    }
    secret_store::delete(APP_KEYRING_SERVICE, KEYRING_GITHUB_REFRESH_TOKEN);
    secret_store::delete(APP_KEYRING_SERVICE, KEYRING_GITHUB_USER_LOGIN);
}

/// Connected GitHub account, read from the keychain.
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

/// Complete login: asks for the code, publishes it to the interface, waits for
/// the confirmation and stores the session.
pub(crate) async fn device_login(cancel: &CancelToken, reporter: &Reporter) -> Result<SyncState> {
    let state = match run_device_login(cancel, reporter).await {
        Ok(Some(state)) => state,
        Ok(None) => super::cancelled_state(),
        // The error rises: turning it into state only hid it from the journal and left on the screen
        // the `sync_login_error` key, with no reason.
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

    // The address comes from the response; only one from GitHub itself is shown and opened.
    if !code
        .verification_uri
        .starts_with(GITHUB_VERIFICATION_PREFIX)
    {
        return Err(anyhow!(
            "GitHub returned an unexpected confirmation address"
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
    // Opening the browser is a convenience: the code and the address are already on screen.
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

    // The account name is only for display: failing here does not undo the login.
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
