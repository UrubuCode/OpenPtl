use super::*;
use rand::{rngs::OsRng, RngCore};

pub(crate) fn finalize_auth_result(
    reporter: &Reporter,
    result: std::result::Result<Result<CallbackAuthData>, tokio::time::error::Elapsed>,
) -> Result<SyncState> {
    let state = match result {
        Ok(Ok(auth_data)) => {
            store_refresh_token(&auth_data.refresh_token)?;
            if let Some(ref email) = auth_data.email {
                store_user_field(KEYRING_USER_EMAIL, email).ok();
            }
            if let Some(ref name) = auth_data.name {
                store_user_field(KEYRING_USER_NAME, name).ok();
            }
            if let Some(ref picture_url) = auth_data.picture_url {
                store_user_field(KEYRING_USER_PICTURE, picture_url).ok();
            }

            let message = if let Some(ref name) = auth_data.name {
                let email = auth_data.email.as_deref().unwrap_or("");
                let mut params = HashMap::new();
                params.insert("name".to_string(), name.clone());
                params.insert("email".to_string(), email.to_string());
                BackendMessage::with_params("sync_login_connected_as", params)
            } else {
                BackendMessage::key("sync_login_connected")
            };

            SyncState::ok(message, None)
        }
        Ok(Err(error)) => {
            let mut params = HashMap::new();
            params.insert("reason".to_string(), format!("{}", error));
            SyncState::error(BackendMessage::with_params("sync_login_error", params))
        }
        Err(_) => SyncState::error("sync_login_timeout"),
    };

    reporter.status(state.clone());
    Ok(state)
}

/// Decrypts the callback payload with the key of THIS login.
///
/// The previous version derived the key from `SHA-256(client_id)`, and Google's
/// `client_id` is public and travelled in the same URL: it protected nothing.
pub(crate) fn decrypt_callback_data(
    encrypted_b64: &str,
    key_bytes: &[u8; 32],
) -> Result<CallbackAuthData> {
    let bytes = URL_SAFE_NO_PAD
        .decode(encrypted_b64)
        .context("Invalid base64 in the callback")?;

    if bytes.len() < 12 + 16 {
        return Err(anyhow!("callback payload too short"));
    }

    let (iv_bytes, ciphertext) = bytes.split_at(12);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key_bytes));
    let plaintext = cipher
        .decrypt(Nonce::from_slice(iv_bytes), ciphertext)
        .map_err(|_| anyhow!("failed to decrypt the auth callback"))?;

    serde_json::from_slice(&plaintext).context("Invalid JSON in the decrypted callback")
}

pub(crate) fn parse_auth_callback_query(query: &str) -> std::collections::HashMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| {
            let mut parts = pair.splitn(2, '=');
            let key = parts.next()?;
            let value = parts.next().unwrap_or("");
            Some((
                urlencoding::decode(key).unwrap_or_default().to_string(),
                urlencoding::decode(value).unwrap_or_default().to_string(),
            ))
        })
        .collect()
}

#[derive(Debug, Deserialize)]
pub(crate) struct CallbackAuthData {
    refresh_token: String,
    email: Option<String>,
    name: Option<String>,
    picture_url: Option<String>,
}

pub(crate) async fn wait_for_callback(
    listener: &TcpListener,
    secrets: &LoginSecrets,
) -> Result<CallbackAuthData> {
    let (mut stream, _) = listener
        .accept()
        .await
        .context("Failed to accept the connection")?;

    let mut buf = vec![0u8; 8192];
    let n = stream
        .read(&mut buf)
        .await
        .context("Failed to read the request")?;
    let request = String::from_utf8_lossy(&buf[..n]);

    let first_line = request.lines().next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("");

    let query = path.split('?').nth(1).unwrap_or("");
    let params = parse_auth_callback_query(query);

    if let Some(error) = params.get("error") {
        let html = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
            <html><body><h2>{}</h2><p>{}</p>\
            <script>setTimeout(()=>window.close(),2000)</script></body></html>",
            escape_html(&crate::lang::tr("Login error")),
            escape_html(error)
        );
        stream.write_all(html.as_bytes()).await.ok();
        stream.flush().await.ok();
        return Err(anyhow!("Login failed: {}", error));
    }

    // The `state` that came back MUST be the one this application generated.
    // Without this check, whoever hit the loopback port within the five-minute
    // window injected a refresh token of their own, and the vault started
    // synchronizing to their Drive.
    let returned = params.get("state").map(String::as_str).unwrap_or("");
    if returned != secrets.state {
        let html = refusal_page(&crate::lang::tr("Login return not recognized"));
        stream.write_all(html.as_bytes()).await.ok();
        stream.flush().await.ok();
        return Err(anyhow!("callback state does not match"));
    }

    // Encrypted path only. The legacy plain-text one accepted `refresh_token` in
    // the query, which stays in the browser history and in the logs of whoever is
    // on the path.
    let encrypted = params
        .get("data")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("callback without an encrypted payload"))?;
    let auth_data = decrypt_callback_data(encrypted, &secrets.key)?;

    let fallback_name = crate::lang::tr("user");
    let display_name = auth_data.name.as_deref().unwrap_or(&fallback_name);
    let html = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
        <html><body style=\"font-family:system-ui;text-align:center;padding:60px\">\
        <h2>{}</h2>\
        <p>{}</p>\
        <script>setTimeout(()=>window.close(),2000)</script></body></html>",
        escape_html(&crate::lang::tr_args("Connected as {}", &[&display_name])),
        escape_html(&crate::lang::tr("You can close this window."))
    );
    stream.write_all(html.as_bytes()).await.ok();
    stream.flush().await.ok();

    Ok(auth_data)
}

/// Renews the access token, falling back to the reserve servers if needed.
///
/// Each attempt SENDS the refresh token to the server. The fallback list
/// includes addresses that come from the official repository, so sending the
/// token to all of them until one answers hands the Drive credential to every
/// operator on the list — not only the one the user chose.
///
/// Two rules close this: `https` only, and the fallback is tried only when the
/// failure was one of REACH (network, DNS, timeout). An answer from a live
/// server means it received the token; falling through to the next one there
/// would be spreading the credential for nothing.
pub(crate) async fn access_token_from_refresh_with_fallback(
    primary: &str,
    fallbacks: &[String],
) -> Result<String> {
    let first = try_refresh_token(primary).await;
    let Err(error) = first else {
        return first;
    };

    if !is_unreachable(&error) {
        return Err(error);
    }

    for fallback in fallbacks {
        if fallback == primary || !fallback.starts_with("https://") {
            continue;
        }
        if let Ok(token) = try_refresh_token(fallback).await {
            return Ok(token);
        }
    }
    Err(error)
}

/// Was the failure one of reaching the server, rather than an answer from it?
///
/// A server that answered — even with an error — has already received the token.
fn is_unreachable(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| match cause.downcast_ref::<reqwest::Error>() {
            Some(request) => request.is_connect() || request.is_timeout() || request.is_request(),
            None => false,
        })
}

pub(crate) async fn try_refresh_token(server_address: &str) -> Result<String> {
    let refresh_token = load_refresh_token()?;
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .unwrap_or_else(|_| Client::new());

    let response = client
        .post(format!("{}/auth/refresh-token", server_address))
        .json(&serde_json::json!({ "refresh_token": refresh_token }))
        .send()
        .await
        .context("Failed to renew the access token through the worker")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Failed to renew the token ({}). Log in again. {}",
            status,
            body
        ));
    }

    let data: RefreshTokenResponse = response
        .json()
        .await
        .context("Failed to read the refresh response")?;

    Ok(data.access_token)
}

pub(crate) fn store_refresh_token(token: &str) -> Result<()> {
    secret_store::set(APP_KEYRING_SERVICE, KEYRING_REFRESH_TOKEN, token)
        .context("Failed to save the refresh token in the keychain")
}

pub(crate) fn load_refresh_token() -> Result<String> {
    secret_store::get(APP_KEYRING_SERVICE, KEYRING_REFRESH_TOKEN)
        .context("Refresh token missing. Log in first.")
}

pub(crate) fn store_user_field(key: &str, value: &str) -> Result<()> {
    secret_store::set(APP_KEYRING_SERVICE, key, value)
        .context("Failed to save the value in the keychain")
}

pub(crate) fn load_user_field(key: &str) -> Result<String> {
    secret_store::get(APP_KEYRING_SERVICE, key).context("Field missing from the keychain")
}

pub(crate) fn delete_keyring_field(key: &str) {
    secret_store::delete(APP_KEYRING_SERVICE, key);
}

#[derive(Debug, Deserialize)]
pub(crate) struct RefreshTokenResponse {
    access_token: String,
}

/// Opens the system browser at the login address. Tauri did this through a
/// plugin; here it is the operating system's standard command.
pub(crate) fn open_login_url(url: &str) -> Result<()> {
    open::that_detached(url).with_context(|| format!("Failed to open the browser at {url}"))
}

/// Secrets of ONE login, generated by the application before it opens the browser.
///
/// They replace two wrong things in the previous flow. The `state` was generated
/// by the worker, so the application had nothing to check: anyone who hit the
/// loopback port within the five-minute window injected a refresh token of
/// their own, and the vault started synchronizing to their Drive. And the
/// callback "encryption" used `SHA-256(client_id)`, with the `client_id` public
/// and travelling in the same URL — obfuscation, not encryption.
#[derive(Debug, Clone)]
pub(crate) struct LoginSecrets {
    /// Returned by the worker and checked here.
    pub state: String,
    /// Encrypts the callback payload. Valid for this login only.
    pub key: [u8; 32],
}

impl LoginSecrets {
    pub fn fresh() -> Self {
        let mut state = [0u8; 24];
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut state);
        OsRng.fill_bytes(&mut key);

        Self {
            state: URL_SAFE_NO_PAD.encode(state),
            key,
        }
    }

    /// The key as the worker receives it.
    pub fn key_param(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key)
    }
}

/// Escapes text that goes inside the HTML of the return page.
///
/// The `error` parameter comes from the query and was reflected raw: a forged
/// link was enough to inject script into the page served by the loopback.
fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Page served when the login return is refused.
fn refusal_page(reason: &str) -> String {
    format!(
        "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
        <html><body style=\"font-family:system-ui;text-align:center;padding:60px\">\
        <h2>{}</h2><p>{}</p></body></html>",
        escape_html(&crate::lang::tr("Login refused")),
        escape_html(reason)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each login generates its own secrets.
    #[test]
    fn each_login_gets_fresh_secrets() {
        let first = LoginSecrets::fresh();
        let second = LoginSecrets::fresh();
        assert_ne!(first.state, second.state);
        assert_ne!(first.key, second.key);
        assert_eq!(
            URL_SAFE_NO_PAD
                .decode(first.key_param())
                .expect("base64")
                .len(),
            32
        );
    }

    /// The payload encrypted by the worker opens with this login's key, and only with it.
    ///
    /// Reproduces what the worker does: AES-256-GCM with a 12-byte nonce in front,
    /// everything in base64url.
    #[test]
    fn a_callback_payload_opens_only_with_its_own_key() {
        use aes_gcm::aead::Aead;

        let secrets = LoginSecrets::fresh();
        let payload = serde_json::json!({
            "refresh_token": "token-de-teste",
            "email": "alguem@exemplo.com",
            "name": "Alguem",
            "picture_url": null,
        });

        let iv = [7u8; 12];
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&secrets.key));
        let sealed = cipher
            .encrypt(
                Nonce::from_slice(&iv),
                serde_json::to_vec(&payload).expect("json").as_ref(),
            )
            .expect("cifra");

        let mut combined = Vec::with_capacity(12 + sealed.len());
        combined.extend_from_slice(&iv);
        combined.extend_from_slice(&sealed);
        let encoded = URL_SAFE_NO_PAD.encode(&combined);

        let opened = decrypt_callback_data(&encoded, &secrets.key).expect("decrypts");
        assert_eq!(opened.refresh_token, "token-de-teste");

        let other = LoginSecrets::fresh();
        assert!(
            decrypt_callback_data(&encoded, &other.key).is_err(),
            "another login's key cannot open this callback"
        );
    }

    /// The callback `error` cannot inject HTML into the loopback page.
    #[test]
    fn the_error_parameter_cannot_inject_html() {
        let escaped = escape_html("<script>alert('x')</script>");
        assert!(!escaped.contains('<'));
        assert!(!escaped.contains('>'));
        assert!(escaped.contains("&lt;script&gt;"));
    }
}
