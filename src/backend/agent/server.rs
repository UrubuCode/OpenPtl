//! A conversa com uma ponte: uma linha de JSON por mensagem, com vários pedidos
//! ao mesmo tempo. A ponte que sai leva junto os pedidos e as conexões dela.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, Semaphore};

use super::requests::{Client, Refusal, Request};
use super::AgentLink;
use crate::backend::local_channel::listen;
use crate::libs::browser_link::AGENT_PROTOCOL_VERSION;
use crate::libs::cancel::{CancelOnDrop, CancelToken};

const MAX_BRIDGES: usize = 8;
const MAX_LINE: u64 = 64 * 1024;
const MAX_NAME: usize = 40;
/// Pedidos abertos de uma ponte.
const MAX_CALLS: usize = 16;

pub(super) async fn serve(path: PathBuf, link: Arc<AgentLink>) -> io::Result<()> {
    listen(path, MAX_BRIDGES, |stream| {
        let link = Arc::clone(&link);
        async move {
            // Ponte que some ou manda lixo só perde a própria conexão.
            let _ = converse(stream, link).await;
        }
    })
    .await
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Control {
    Hello { version: u32, agent: String },
    Cancel { target: u64 },
}

pub(super) async fn converse<S>(stream: S, link: Arc<AgentLink>) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    static CLIENTS: AtomicU64 = AtomicU64::new(1);

    let (input, mut output) = tokio::io::split(stream);
    let mut input = BufReader::new(input);
    let (send, mut outbox) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(message) = outbox.recv().await {
            let line = format!("{message}\n");
            if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
                return;
            }
        }
        let _ = output.shutdown().await;
    });

    let Some(hello) = read_line(&mut input).await? else {
        return Ok(());
    };
    let Ok(Control::Hello { version, agent }) = serde_json::from_slice(&hello) else {
        return Ok(());
    };
    if version != AGENT_PROTOCOL_VERSION {
        let _ = send.send(json!({ "kind": "incompatible_version" }));
        return Ok(());
    }
    let _ = send.send(json!({ "kind": "hello" }));

    // Sair daqui, por qualquer motivo, derruba o que é desta ponte.
    let gone = CancelOnDrop::new(CancelToken::new());
    let client = Arc::new(Client {
        id: CLIENTS.fetch_add(1, Ordering::Relaxed),
        agent: harmless(&agent),
        gone: gone.token(),
    });
    let calls = Calls::default();
    let _leaving = CancelAll(calls.clone());
    let slots = Arc::new(Semaphore::new(MAX_CALLS));

    while let Some(line) = read_line(&mut input).await? {
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            break;
        };
        if let Ok(Control::Cancel { target }) = serde_json::from_value(message.clone()) {
            calls.end(target);
            continue;
        }
        let Some(id) = message["id"].as_u64() else {
            break;
        };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            let _ = send.send(json!({ "id": id, "error": "Pedidos demais ao mesmo tempo." }));
            continue;
        };
        let call = calls.begin(id);
        let (link, client) = (Arc::clone(&link), Arc::clone(&client));
        let (send, calls) = (send.clone(), calls.clone());
        tokio::spawn(async move {
            let _slot = slot;
            let answer = match serde_json::from_value::<Request>(message) {
                Ok(request) => link.handle(&client, request, call).await,
                Err(_) => Err(Refusal::from("Pedido inválido.")),
            };
            let _ = send.send(match answer {
                Ok(data) => json!({ "id": id, "data": data }),
                Err(Refusal(text)) => json!({ "id": id, "error": text }),
            });
            calls.end(id);
        });
    }
    Ok(())
}

/// Pedidos em andamento.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<HashMap<u64, CancelToken>>>);

impl Calls {
    fn begin(&self, id: u64) -> CancelToken {
        let call = CancelToken::new();
        if let Ok(mut calls) = self.0.lock() {
            calls.insert(id, call.clone());
        }
        call
    }

    fn end(&self, id: u64) {
        let found = self.0.lock().ok().and_then(|mut calls| calls.remove(&id));
        if let Some(call) = found {
            call.cancel();
        }
    }
}

/// Cancela o que sobrou quando a conversa termina, por qualquer motivo.
struct CancelAll(Calls);

impl Drop for CancelAll {
    fn drop(&mut self) {
        if let Ok(mut calls) = self.0 .0.lock() {
            for (_, call) in calls.drain() {
                call.cancel();
            }
        }
    }
}

async fn read_line(input: &mut (impl AsyncBufReadExt + Unpin)) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut limited = (&mut *input).take(MAX_LINE);
    limited.read_until(b'\n', &mut line).await?;
    match line.last() {
        Some(b'\n') => Ok(Some(line)),
        None => Ok(None),
        // Cortada ou grande demais.
        Some(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// Vem de fora e vai para a tela.
fn harmless(name: &str) -> String {
    let kept = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " .-_()".contains(*c));
    let name: String = kept.take(MAX_NAME).collect();
    match name.trim() {
        "" => "IA sem nome".to_string(),
        name => name.to_string(),
    }
}
