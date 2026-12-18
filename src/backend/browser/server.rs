//! O canal local: named pipe no Windows, socket de arquivo nos demais.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::requests::Conversation;
use super::BrowserLink;
use crate::libs::browser_link::{frame, frame_length};

/// Conexões ao mesmo tempo. Cada ação na extensão usa uma, por instantes.
const MAX_CONNECTIONS: usize = 8;
/// Conexão parada é derrubada, para não ocupar vaga.
const IDLE_LIMIT: Duration = Duration::from_secs(30);

/// Escuta até o runtime encerrar. Só volta se não conseguir abrir o canal.
#[cfg(windows)]
pub(super) async fn serve(path: PathBuf, link: Arc<BrowserLink>) -> io::Result<()> {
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
        attend(client, &slots, &link).await;
    }
}

#[cfg(unix)]
pub(super) async fn serve(path: PathBuf, link: Arc<BrowserLink>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // Sobra de uma queda. A trava de instância garante que não é de outro
    // OpenPtl aberto.
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    loop {
        let (client, _) = listener.accept().await?;
        attend(client, &slots, &link).await;
    }
}

async fn attend<S>(client: S, slots: &Arc<Semaphore>, link: &Arc<BrowserLink>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Ok(slot) = Arc::clone(slots).acquire_owned().await else {
        return;
    };
    let conversation = Conversation::new(Arc::clone(link));
    tokio::spawn(async move {
        let _slot = slot;
        // Cliente que some ou manda lixo só perde a própria conexão.
        let _ = converse(client, conversation).await;
    });
}

async fn converse<S>(mut client: S, mut conversation: Conversation) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let body = tokio::time::timeout(IDLE_LIMIT, read_request(&mut client)).await??;
        // Abrir o cofre gasta segundos no Argon2, ou minutos no Ledger: fora
        // das threads do runtime.
        let (returned, answer) = tokio::task::spawn_blocking(move || {
            let answer = conversation.answer(&body);
            (conversation, answer)
        })
        .await
        .map_err(io::Error::other)?;
        conversation = returned;
        client
            .write_all(&frame(answer.to_string().as_bytes())?)
            .await?;
        client.flush().await?;
    }
}

pub(super) async fn read_request(
    client: &mut (impl AsyncRead + Unpin),
) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut prefix = [0u8; 4];
    client.read_exact(&mut prefix).await?;
    let mut body = Zeroizing::new(vec![0u8; frame_length(prefix)?]);
    client.read_exact(&mut body).await?;
    Ok(body)
}
