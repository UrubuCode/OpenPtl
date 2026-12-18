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

/// Decifra o payload do callback com a chave DESTE login.
///
/// A versão anterior derivava a chave de `SHA-256(client_id)`, e o `client_id`
/// do Google é público e viajava na mesma URL: não protegia nada.
pub(crate) fn decrypt_callback_data(
    encrypted_b64: &str,
    key_bytes: &[u8; 32],
) -> Result<CallbackAuthData> {
    let bytes = URL_SAFE_NO_PAD
        .decode(encrypted_b64)
        .context("base64 invalido no callback")?;

    if bytes.len() < 12 + 16 {
        return Err(anyhow!("payload de callback muito curto"));
    }

    let (iv_bytes, ciphertext) = bytes.split_at(12);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key_bytes));
    let plaintext = cipher
        .decrypt(Nonce::from_slice(iv_bytes), ciphertext)
        .map_err(|_| anyhow!("falha ao descriptografar callback de auth"))?;

    serde_json::from_slice(&plaintext).context("JSON invalido no callback decriptado")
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
        .context("Falha ao aceitar conexao")?;

    let mut buf = vec![0u8; 8192];
    let n = stream
        .read(&mut buf)
        .await
        .context("Falha ao ler request")?;
    let request = String::from_utf8_lossy(&buf[..n]);

    let first_line = request.lines().next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("");

    let query = path.split('?').nth(1).unwrap_or("");
    let params = parse_auth_callback_query(query);

    if let Some(error) = params.get("error") {
        let html = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n\
            <html><body><h2>Erro no login</h2><p>{}</p>\
            <script>setTimeout(()=>window.close(),2000)</script></body></html>",
            escape_html(error)
        );
        stream.write_all(html.as_bytes()).await.ok();
        stream.flush().await.ok();
        return Err(anyhow!("Login falhou: {}", error));
    }

    // O `state` que voltou TEM de ser o que este aplicativo gerou. Sem essa
    // conferencia, quem acertasse a porta de loopback dentro da janela de cinco
    // minutos injetava um refresh token proprio, e o cofre passava a sincronizar
    // para o Drive dele.
    let returned = params.get("state").map(String::as_str).unwrap_or("");
    if returned != secrets.state {
        let html = refusal_page("Retorno de login nao reconhecido");
        stream.write_all(html.as_bytes()).await.ok();
        stream.flush().await.ok();
        return Err(anyhow!("state do callback nao confere"));
    }

    // Só o caminho cifrado. O legado em texto puro aceitava `refresh_token` na
    // query, que fica no histórico do navegador e nos logs de quem estiver no
    // caminho.
    let encrypted = params
        .get("data")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("callback sem payload cifrado"))?;
    let auth_data = decrypt_callback_data(encrypted, &secrets.key)?;

    let display_name = auth_data.name.as_deref().unwrap_or("usuario");
    let html = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
        <html><body style=\"font-family:system-ui;text-align:center;padding:60px\">\
        <h2>Conectado como {}</h2>\
        <p>Pode fechar esta janela.</p>\
        <script>setTimeout(()=>window.close(),2000)</script></body></html>",
        escape_html(display_name)
    );
    stream.write_all(html.as_bytes()).await.ok();
    stream.flush().await.ok();

    Ok(auth_data)
}

/// Renova o access token, caindo para os servidores de reserva se preciso.
///
/// Cada tentativa ENVIA o refresh token ao servidor. A lista de reserva inclui
/// endereços que vêm do repositório oficial, então mandar o token para todos
/// até um responder entrega a credencial do Drive a cada operador da lista —
/// não só ao que o usuário escolheu.
///
/// Duas regras fecham isso: só `https`, e a reserva só é tentada quando a falha
/// foi de ALCANCE (rede, DNS, tempo esgotado). Resposta de um servidor vivo
/// significa que ele recebeu o token; cair para o próximo ali seria espalhar a
/// credencial por nada.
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

/// A falha foi de alcançar o servidor, não de resposta dele?
///
/// Um servidor que respondeu — ainda que com erro — já recebeu o token.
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
        .context("Falha ao renovar access token via worker")?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Falha ao renovar token ({}). Execute login novamente. {}",
            status,
            body
        ));
    }

    let data: RefreshTokenResponse = response
        .json()
        .await
        .context("Falha ao ler resposta de refresh")?;

    Ok(data.access_token)
}

pub(crate) fn store_refresh_token(token: &str) -> Result<()> {
    secret_store::set(APP_KEYRING_SERVICE, KEYRING_REFRESH_TOKEN, token)
        .context("Falha ao salvar refresh token no keychain")
}

pub(crate) fn load_refresh_token() -> Result<String> {
    secret_store::get(APP_KEYRING_SERVICE, KEYRING_REFRESH_TOKEN)
        .context("Refresh token ausente. Faca login primeiro.")
}

pub(crate) fn store_user_field(key: &str, value: &str) -> Result<()> {
    secret_store::set(APP_KEYRING_SERVICE, key, value).context("Falha ao salvar dado no keychain")
}

pub(crate) fn load_user_field(key: &str) -> Result<String> {
    secret_store::get(APP_KEYRING_SERVICE, key).context("Campo ausente no keychain")
}

pub(crate) fn delete_keyring_field(key: &str) {
    secret_store::delete(APP_KEYRING_SERVICE, key);
}

#[derive(Debug, Deserialize)]
pub(crate) struct RefreshTokenResponse {
    access_token: String,
}

/// Abre o navegador do sistema no endereço de login. O Tauri fazia isso por um
/// plugin; aqui é o comando padrão do sistema operacional.
pub(crate) fn open_login_url(url: &str) -> Result<()> {
    open::that_detached(url).with_context(|| format!("Falha ao abrir o navegador em {url}"))
}

/// Segredos de UM login, gerados pelo aplicativo antes de abrir o navegador.
///
/// Substituem duas coisas erradas do fluxo anterior. O `state` era gerado pelo
/// worker, então o aplicativo não tinha o que conferir: qualquer um que
/// acertasse a porta de loopback dentro da janela de cinco minutos injetava um
/// refresh token próprio, e o cofre passava a sincronizar para o Drive dele. E
/// a "cifra" do callback usava `SHA-256(client_id)`, com o `client_id` público
/// e viajando na mesma URL — ofuscação, não cifra.
#[derive(Debug, Clone)]
pub(crate) struct LoginSecrets {
    /// Devolvido pelo worker e conferido aqui.
    pub state: String,
    /// Cifra o payload do callback. Vale para este login só.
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

    /// A chave como o worker a recebe.
    pub fn key_param(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key)
    }
}

/// Escapa texto que vai para dentro do HTML da página de retorno.
///
/// O parâmetro `error` vem da query e era refletido cru: bastava um link
/// forjado para injetar script na página servida pelo loopback.
fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Página servida quando o retorno do login é recusado.
fn refusal_page(reason: &str) -> String {
    format!(
        "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n\
        <html><body style=\"font-family:system-ui;text-align:center;padding:60px\">\
        <h2>Login recusado</h2><p>{}</p></body></html>",
        escape_html(reason)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cada login gera segredos proprios.
    #[test]
    fn each_login_gets_fresh_secrets() {
        let um = LoginSecrets::fresh();
        let dois = LoginSecrets::fresh();
        assert_ne!(um.state, dois.state);
        assert_ne!(um.key, dois.key);
        assert_eq!(
            URL_SAFE_NO_PAD
                .decode(um.key_param())
                .expect("base64")
                .len(),
            32
        );
    }

    /// O payload cifrado pelo worker abre com a chave deste login, e so com ela.
    ///
    /// Reproduz o que o worker faz: AES-256-GCM com nonce de 12 bytes na frente,
    /// tudo em base64url.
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

        let aberto = decrypt_callback_data(&encoded, &secrets.key).expect("decifra");
        assert_eq!(aberto.refresh_token, "token-de-teste");

        let outra = LoginSecrets::fresh();
        assert!(
            decrypt_callback_data(&encoded, &outra.key).is_err(),
            "a chave de outro login nao pode abrir este callback"
        );
    }

    /// O `error` do callback nao pode injetar HTML na pagina do loopback.
    #[test]
    fn the_error_parameter_cannot_inject_html() {
        let escapado = escape_html("<script>alert('x')</script>");
        assert!(!escapado.contains('<'));
        assert!(!escapado.contains('>'));
        assert!(escapado.contains("&lt;script&gt;"));
    }
}
