//! The side of the bridge that talks to the open OpenPtl.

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

const CLOSED: &str = "OpenPtl is closed. Ask the user to open the application.";
const DROPPED: &str = "OpenPtl closed before answering. The command may have been executed.";
const OUTDATED: &str = "This bridge does not understand what OpenPtl answered. Ask the user to \
                        update OpenPtl and this bridge to the same version.";
/// Told apart from `OUTDATED` on purpose.
///
/// One message for every refusal is what made a plain handshake bug look
/// like a version mismatch: the user redid the registration several times
/// for something registering could never fix. Each refusal now says which
/// one it is.
const WRONG_VERSION: &str = "OpenPtl speaks a different version of the bridge protocol. Both come \
                             from the same executable, so an update that reached one and not the \
                             other is the usual cause: ask the user to restart the AI client so \
                             it starts the current bridge.";
const UNPROVED: &str = "OpenPtl did not accept this bridge's key. Ask the user to authorize it on \
                        the Applications page.";
/// The application closes the channel on whoever sends a 64 KiB line, and every
/// connection of this AI would go with it.
const MAX_REQUEST: usize = 60 * 1024;
const TOO_BIG: &str = "The request is too large and was not sent. The command has to fit on the \
                       screen for the user to check: split it into parts.";
const NO_KEY: &str = "This bridge could not make or read its own key, so OpenPtl cannot tell \\
                        which application it is.";
const HELLO_LIMIT: Duration = Duration::from_secs(5);

/// Opens the channel the first time it is needed, and again if it drops.
pub(super) struct App<D> {
    dial: D,
    agent: Mutex<String>,
    /// The enrolment code, when the client was registered with one.
    ///
    /// Presented on every greeting and spent on the first: afterwards
    /// the application knows this key and ignores it. It stays in the
    /// client config, inert, which is why it must be worth nothing once
    /// used.
    token: Option<String>,
    line: tokio::sync::Mutex<Option<Line>>,
    /// Closes the channel, and with it everything the application opened for this AI.
    over: CancelToken,
}

#[derive(Clone)]
struct Line {
    send: mpsc::UnboundedSender<Value>,
    waiting: Waiting,
}

/// `None` after the channel dropped.
type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>>;

impl<D> App<D> {
    pub(super) fn new(dial: D, token: Option<String>) -> Self {
        Self {
            dial,
            agent: Mutex::new("AI".into()),
            line: Default::default(),
            over: CancelToken::new(),
            token,
        }
    }

    /// How the AI introduced itself. It goes to the window, with the caveat shown there.
    pub(super) fn introduce(&self, client: &Value) {
        let name = client["title"].as_str().or(client["name"].as_str());
        if let Some(name) = name {
            *lock(&self.agent) = name.chars().take(100).collect();
        }
    }

    pub(super) fn close(&self) {
        self.over.cancel();
    }

    /// `None` if the AI cancelled.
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
        let greeting = greet(stream, agent, self.token.clone(), self.over.clone());
        let line = tokio::time::timeout(HELLO_LIMIT, greeting)
            .await
            .map_err(|_| "OpenPtl did not respond.")??;
        *slot = Some(line.clone());
        Ok(line)
    }
}

async fn greet<S>(
    stream: S,
    agent: String,
    token: Option<String>,
    over: CancelToken,
) -> Result<Line, &'static str>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (input, mut output) = tokio::io::split(stream);
    let mut input = BufReader::new(input).lines();

    // This bridge's own key. The public half is the identity the person
    // approves in the window; the private half never leaves the keychain
    // and never crosses the channel -- it only signs.
    let identity = super::identity::load_or_make().map_err(|_| NO_KEY)?;
    let hello = json!({
        "kind": "hello",
        "version": AGENT_PROTOCOL_VERSION,
        "agent": agent,
        "key": identity.public_hex(),
        // Presented every time and spent only on the first. After that
        // the application knows this key and the code is inert -- which
        // it has to be, because it stays in the client config file.
        "token": token,
    });
    let sent = output.write_all(format!("{hello}\n").as_bytes()).await;
    sent.map_err(|_| CLOSED)?;

    let answer = input.next_line().await.ok().flatten().ok_or(CLOSED)?;
    let answer: Value = serde_json::from_str(&answer).map_err(|_| OUTDATED)?;
    match answer["kind"].as_str() {
        // The built-in path. OpenPtl asked the operating system who
        // connected, recognised this executable as its own, and wants no
        // proof -- so the greeting is already over.
        //
        // The bridge has to accept BOTH shapes, and that is not a
        // courtesy: the same binary is the bridge and the application, so
        // whether a challenge arrives depends on how the bridge was
        // started, not on which version it is. Demanding one broke every
        // call with a message about versions, which is the one thing it
        // was not.
        Some("hello") => {}
        Some("challenge") => {
            let nonce = answer["nonce"]
                .as_str()
                .and_then(|text| crate::libs::app_identity::unhex(text).ok())
                .ok_or(OUTDATED)?;
            let proof = json!({ "kind": "proof", "signature": identity.prove(&nonce) });
            let sent = output.write_all(format!("{proof}\n").as_bytes()).await;
            sent.map_err(|_| CLOSED)?;

            let answer = input.next_line().await.ok().flatten().ok_or(CLOSED)?;
            let answer: Value = serde_json::from_str(&answer).map_err(|_| OUTDATED)?;
            match answer["kind"].as_str() {
                Some("hello") => {}
                Some("unproved_key") => return Err(UNPROVED),
                _ => return Err(OUTDATED),
            }
        }
        Some("incompatible_version") => return Err(WRONG_VERSION),
        _ => return Err(OUTDATED),
    }

    let (send, mut outbox) = mpsc::unbounded_channel::<Value>();
    let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
    let routes = Arc::clone(&waiting);
    // One task holding both halves: ending it really releases the channel.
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
        // Release those waiting, so they learn about the drop.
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
            // Another bridge just took the slot; the application already opens another.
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
