//! O lado da ponte que fala com o OpenPtl aberto.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use super::lock;
use crate::libs::browser_link::AGENT_PROTOCOL_VERSION;
use crate::libs::cancel::CancelToken;

const CLOSED: &str = "O OpenPtl está fechado. Peça ao usuário para abrir o aplicativo.";
const DROPPED: &str = "O OpenPtl fechou antes de responder. O comando pode ter sido executado.";
const OUTDATED: &str = "Esta ponte é de outra versão do OpenPtl. Peça ao usuário para refazer o \
                        cadastro com o comando da página IA do aplicativo.";
/// O aplicativo fecha o canal a quem manda uma linha de 64 KiB, e com ele iriam
/// todas as conexões desta IA.
const MAX_REQUEST: usize = 60 * 1024;
const TOO_BIG: &str = "O pedido é grande demais e não foi enviado. O comando precisa caber na \
                       tela para o usuário conferir: divida em partes.";
const HELLO_LIMIT: Duration = Duration::from_secs(5);

/// Abre o canal na primeira vez que precisa, e de novo se ele cair.
pub(super) struct App<D> {
    dial: D,
    agent: Mutex<String>,
    line: tokio::sync::Mutex<Option<Line>>,
    /// Fecha o canal, e com ele tudo o que o aplicativo abriu para esta IA.
    over: CancelToken,
}

#[derive(Clone)]
struct Line {
    send: mpsc::UnboundedSender<Value>,
    waiting: Waiting,
}

/// `None` depois que o canal caiu.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>>;

impl<D> App<D> {
    pub(super) fn new(dial: D) -> Self {
        Self {
            dial,
            agent: Mutex::new("IA".into()),
            line: Default::default(),
            over: CancelToken::new(),
        }
    }

    /// Como a IA se apresentou. Vai para a janela, com a ressalva de lá.
    pub(super) fn introduce(&self, client: &Value) {
        let name = client["title"].as_str().or(client["name"].as_str());
        if let Some(name) = name {
            *lock(&self.agent) = name.chars().take(100).collect();
        }
    }

    pub(super) fn close(&self) {
        self.over.cancel();
    }

    /// `None` se a IA cancelou.
    pub(super) async fn ask<S, F>(
        &self,
        mut request: Value,
        call: &CancelToken,
    ) -> Option<Result<Value, String>>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
        F: Future<Output = io::Result<S>> + Send,
        D: Fn() -> F,
    {
        static IDS: AtomicU64 = AtomicU64::new(1);

        if request.to_string().len() > MAX_REQUEST {
            return Some(Err(TOO_BIG.into()));
        }
        let line = tokio::select! {
            () = call.cancelled() => return None,
            line = self.line() => line,
        };
        let line = match line {
            Ok(line) => line,
            Err(text) => return Some(Err(text.into())),
        };
        let id = IDS.fetch_add(1, Ordering::Relaxed);
        request["id"] = json!(id);
        let (reply, answered) = oneshot::channel();
        match lock(&line.waiting).as_mut() {
            Some(waiting) => waiting.insert(id, reply),
            None => return Some(Err(CLOSED.into())),
        };
        let _ = line.send.send(request);
        tokio::select! {
            biased;
            () = call.cancelled() => {
                let _ = line.send.send(json!({ "kind": "cancel", "target": id }));
                if let Some(waiting) = lock(&line.waiting).as_mut() {
                    waiting.remove(&id);
                }
                None
            }
            answer = answered => Some(match answer {
                Ok(mut answer) => match answer["error"].as_str() {
                    Some(text) => Err(text.to_string()),
                    None => Ok(answer["data"].take()),
                },
                Err(_) => Err(DROPPED.into()),
            }),
        }
    }

    async fn line<S, F>(&self) -> Result<Line, &'static str>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
        F: Future<Output = io::Result<S>> + Send,
        D: Fn() -> F,
    {
        let mut slot = self.line.lock().await;
        if let Some(line) = slot.as_ref() {
            if lock(&line.waiting).is_some() {
                return Ok(line.clone());
            }
        }
        let stream = (self.dial)().await.map_err(|_| CLOSED)?;
        let agent = lock(&self.agent).clone();
        let greeting = greet(stream, agent, self.over.clone());
        let line = tokio::time::timeout(HELLO_LIMIT, greeting)
            .await
            .map_err(|_| "O OpenPtl não respondeu.")??;
        *slot = Some(line.clone());
        Ok(line)
    }
}

async fn greet<S>(stream: S, agent: String, over: CancelToken) -> Result<Line, &'static str>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (input, mut output) = tokio::io::split(stream);
    let mut input = BufReader::new(input).lines();
    let hello = json!({ "kind": "hello", "version": AGENT_PROTOCOL_VERSION, "agent": agent });
    let sent = output.write_all(format!("{hello}\n").as_bytes()).await;
    sent.map_err(|_| CLOSED)?;
    let answer = input.next_line().await.ok().flatten().ok_or(CLOSED)?;
    let answer: Value = serde_json::from_str(&answer).map_err(|_| OUTDATED)?;
    if answer["kind"] != "hello" {
        return Err(OUTDATED);
    }

    let (send, mut outbox) = mpsc::unbounded_channel::<Value>();
    let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
    let routes = Arc::clone(&waiting);
    // Uma tarefa só com as duas metades: terminar solta o canal de fato.
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = over.cancelled() => break,
                message = outbox.recv() => {
                    let Some(message) = message else { break };
                    if output.write_all(format!("{message}\n").as_bytes()).await.is_err() {
                        break;
                    }
                }
                line = input.next_line() => {
                    let Ok(Some(line)) = line else { break };
                    let Ok(answer) = serde_json::from_str::<Value>(&line) else { break };
                    let id = answer["id"].as_u64().unwrap_or_default();
                    let found = lock(&routes).as_mut().and_then(|waiting| waiting.remove(&id));
                    if let Some(reply) = found {
                        let _ = reply.send(answer);
                    }
                }
            }
        }
        // Solta quem espera, que assim fica sabendo da queda.
        *lock(&routes) = None;
    });
    Ok(Line { send, waiting })
}

#[cfg(windows)]
pub(super) async fn dial(
    path: &Path,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    const ERROR_PIPE_BUSY: i32 = 231;
    for _ in 0..20 {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(path) {
            // Outra ponte acabou de tomar a vaga; o aplicativo já abre outra.
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            other => return other,
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

#[cfg(unix)]
pub(super) async fn dial(path: &Path) -> io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}
