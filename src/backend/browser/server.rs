//! The conversation with the extension's bridge, over the local channel.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

use super::requests::Conversation;
use super::BrowserLink;
use crate::backend::local_channel::listen;
use crate::libs::browser_link::{frame, frame_length};

/// Simultaneous connections. Each action in the extension uses one, briefly.
const MAX_CONNECTIONS: usize = 8;
/// An idle connection is dropped, so it does not hold a slot.
const IDLE_LIMIT: Duration = Duration::from_secs(30);

pub(super) async fn serve(path: PathBuf, link: Arc<BrowserLink>) -> io::Result<()> {
    listen(path, MAX_CONNECTIONS, |client| {
        let conversation = Conversation::new(Arc::clone(&link));
        async move {
            // A client that vanishes or sends garbage only loses its own connection.
            let _ = converse(client, conversation).await;
        }
    })
    .await
}

async fn converse<S>(mut client: S, mut conversation: Conversation) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let body = tokio::time::timeout(IDLE_LIMIT, read_request(&mut client)).await??;
        // Opening the vault spends seconds in Argon2, or minutes on the Ledger:
        // keep it off the runtime threads.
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
