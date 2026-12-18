//! Canal local por onde a extensão do navegador fala com o aplicativo.
//!
//! Quem conecta é a ponte `openptl-native-host`, mas qualquer programa do
//! mesmo usuário também consegue. Até existir pareamento, nada do cofre sai
//! por aqui: só o estado e, em compilação de desenvolvimento, um login falso.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Semaphore;

use crate::libs::browser_link::{frame, frame_length, reply, PROTOCOL_VERSION};
use crate::libs::vault::VaultManager;

type SharedVault = Arc<Mutex<VaultManager>>;

/// Conexões ao mesmo tempo. Cada clique na extensão usa uma, por instantes.
const MAX_CONNECTIONS: usize = 8;
/// Conexão parada é derrubada, para não ocupar vaga.
const IDLE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
struct Request {
    v: u32,
    id: String,
    tipo: String,
    #[cfg(debug_assertions)]
    #[serde(default)]
    origem: String,
    #[cfg(debug_assertions)]
    #[serde(default)]
    item: String,
}

/// Escuta até o runtime encerrar. Só volta se não conseguir abrir o canal.
#[cfg(windows)]
pub(super) async fn serve(path: PathBuf, vault: SharedVault) -> io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // `first_pipe_instance` falha se outro programa já ocupou o nome.
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&path)?;
    loop {
        server.connect().await?;
        let next = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&path)?;
        let client = std::mem::replace(&mut server, next);
        attend(client, &slots, &vault).await;
    }
}

#[cfg(unix)]
pub(super) async fn serve(path: PathBuf, vault: SharedVault) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Sobra de uma queda. A trava de instância garante que não é de outro
    // OpenPtl aberto.
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (client, _) = listener.accept().await?;
        attend(client, &slots, &vault).await;
    }
}

async fn attend<S>(client: S, slots: &Arc<Semaphore>, vault: &SharedVault)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Ok(slot) = Arc::clone(slots).acquire_owned().await else {
        return;
    };
    let vault = Arc::clone(vault);
    tokio::spawn(async move {
        let _slot = slot;
        // Cliente que some ou manda lixo só perde a própria conexão.
        let _ = converse(client, vault).await;
    });
}

async fn converse<S>(mut client: S, vault: SharedVault) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let body = tokio::time::timeout(IDLE_LIMIT, read_request(&mut client)).await??;
        let vault = Arc::clone(&vault);
        // Abrir o cofre segura o mutex durante o Argon2: fora do runtime.
        let answer = tokio::task::spawn_blocking(move || answer(&body, &vault))
            .await
            .map_err(io::Error::other)?;
        client
            .write_all(&frame(answer.to_string().as_bytes())?)
            .await?;
        client.flush().await?;
    }
}

async fn read_request(client: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let mut prefix = [0u8; 4];
    client.read_exact(&mut prefix).await?;
    let mut body = vec![0u8; frame_length(prefix)?];
    client.read_exact(&mut body).await?;
    Ok(body)
}

fn answer(body: &[u8], vault: &Mutex<VaultManager>) -> Value {
    let Ok(request) = serde_json::from_slice::<Request>(body) else {
        return reply("", "erro", json!({ "codigo": "pedido_invalido" }));
    };
    if request.v != PROTOCOL_VERSION {
        return reply(
            &request.id,
            "erro",
            json!({ "codigo": "versao_incompativel" }),
        );
    }
    // Trancado tem uma resposta só, seja qual for o pedido.
    if !is_open(vault) {
        return reply(&request.id, "estado", json!({ "estado": "trancado" }));
    }
    if request.tipo == "estado" {
        return reply(&request.id, "estado", json!({ "estado": "nao_pareado" }));
    }
    #[cfg(debug_assertions)]
    if let Some(answer) = sample::answer(&request) {
        return answer;
    }
    reply(
        &request.id,
        "erro",
        json!({ "codigo": "tipo_desconhecido" }),
    )
}

/// Na dúvida, trancado.
fn is_open(vault: &Mutex<VaultManager>) -> bool {
    vault
        .lock()
        .ok()
        .and_then(|vault| vault.status().ok())
        .is_some_and(|status| status.initialized && !status.locked)
}

/// Login falso para desenvolver a extensão antes de o cofre guardar logins de
/// site. Não entra na versão publicada.
#[cfg(debug_assertions)]
mod sample {
    use super::{json, reply, Request, Value};

    const ID: &str = "teste-1";
    const USER: &str = "usuario.teste";
    pub(super) const PASSWORD: &str = "senha-de-teste-123";

    pub(super) fn answer(request: &Request) -> Option<Value> {
        let matches = is_local_origin(&request.origem);
        let answer = match request.tipo.as_str() {
            "listar" if matches => reply(
                &request.id,
                "logins",
                json!([{ "id": ID, "titulo": "Login de teste", "usuario": USER }]),
            ),
            "listar" => reply(&request.id, "logins", json!([])),
            // A origem é comparada de novo: ter listado não autoriza a senha.
            "segredo" if matches && request.item == ID => reply(
                &request.id,
                "segredo",
                json!({ "usuario": USER, "senha": PASSWORD }),
            ),
            "segredo" => reply(&request.id, "erro", json!({ "codigo": "nao_encontrado" })),
            _ => return None,
        };
        Some(answer)
    }

    /// `http://localhost` ou `http://127.0.0.1`, com ou sem porta numérica.
    fn is_local_origin(origin: &str) -> bool {
        let Some(authority) = origin.strip_prefix("http://") else {
            return false;
        };
        let (host, port) = authority.split_once(':').unwrap_or((authority, "80"));
        matches!(host, "localhost" | "127.0.0.1") && port.parse::<u16>().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::browser_link::channel_path;

    const LOCAL: &str = "http://localhost:8765";

    fn vault_in(dir: &tempfile::TempDir, open: bool) -> SharedVault {
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("abrir");
        vault.init("senha-mestra-longa".to_string()).expect("init");
        if !open {
            vault.lock();
        }
        Arc::new(Mutex::new(vault))
    }

    fn request(tipo: &str, origem: &str, item: &str) -> Vec<u8> {
        json!({ "v": 1, "id": "a", "tipo": tipo, "origem": origem, "item": item })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn a_locked_vault_has_a_single_answer() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir, false);
        for tipo in ["estado", "listar", "segredo", "qualquer"] {
            let answer = answer(&request(tipo, LOCAL, "teste-1"), &vault);
            assert_eq!(
                answer,
                reply("a", "estado", json!({ "estado": "trancado" })),
                "{tipo}"
            );
        }
    }

    #[test]
    fn an_open_vault_still_asks_for_pairing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir, true);
        let state = answer(&request("estado", "", ""), &vault);
        assert_eq!(state["dados"]["estado"], "nao_pareado");
        assert_eq!(answer(&request("tudo", "", ""), &vault)["tipo"], "erro");
        assert_eq!(answer(b"{", &vault)["tipo"], "erro");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_sample_login_only_goes_to_a_local_page() {
        let dir = tempfile::tempdir().expect("temp dir");
        let vault = vault_in(&dir, true);
        let listing = answer(&request("listar", LOCAL, ""), &vault).to_string();
        assert!(listing.contains("teste-1") && !listing.contains(sample::PASSWORD));
        let secret = answer(&request("segredo", LOCAL, "teste-1"), &vault);
        assert_eq!(secret["dados"]["senha"], sample::PASSWORD);

        for other in [
            "https://exemplo.com",
            "http://localhost.atacante.org",
            "http://localhost:80@atacante.org",
            "http://127.0.0.1.atacante.org",
            "",
        ] {
            let listing = answer(&request("listar", other, ""), &vault);
            assert_eq!(listing["dados"], json!([]), "{other}");
            let secret = answer(&request("segredo", other, "teste-1"), &vault);
            assert_eq!(secret["tipo"], "erro", "{other}");
        }
    }

    /// Pelo canal de verdade: duas conversas, e um cliente que manda lixo não
    /// derruba o servidor.
    #[tokio::test]
    async fn the_channel_answers_and_survives_garbage() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = channel_path(dir.path());
        let server = tokio::spawn(serve(path.clone(), vault_in(&dir, false)));

        let mut garbage = connect(&path).await;
        garbage
            .write_all(&u32::MAX.to_ne_bytes())
            .await
            .expect("lixo");

        for _ in 0..2 {
            let mut client = connect(&path).await;
            let body = frame(&request("estado", "", "")).expect("quadro");
            client.write_all(&body).await.expect("pedido");
            let answer = read_request(&mut client).await.expect("resposta");
            let answer: Value = serde_json::from_slice(&answer).expect("json");
            assert_eq!(answer["dados"]["estado"], "trancado");
        }
        assert!(!server.is_finished());
        server.abort();
    }

    #[cfg(windows)]
    type Client = tokio::net::windows::named_pipe::NamedPipeClient;
    #[cfg(unix)]
    type Client = tokio::net::UnixStream;

    async fn connect(path: &std::path::Path) -> Client {
        for _ in 0..200 {
            #[cfg(windows)]
            let client = tokio::net::windows::named_pipe::ClientOptions::new().open(path);
            #[cfg(unix)]
            let client = tokio::net::UnixStream::connect(path).await;
            if let Ok(client) = client {
                return client;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("o canal não abriu");
    }
}
