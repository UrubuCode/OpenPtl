//! The conversation with a bridge: one line of JSON per message, with several
//! requests at the same time. A bridge that leaves takes its requests and
//! connections with it.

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
use crate::libs::app_identity;
use crate::libs::browser_link::AGENT_PROTOCOL_VERSION;
use crate::libs::cancel::{CancelOnDrop, CancelToken};

const MAX_BRIDGES: usize = 8;
const MAX_LINE: u64 = 64 * 1024;
const MAX_NAME: usize = 40;
/// Open requests of one bridge.
const MAX_CALLS: usize = 16;

pub(super) async fn serve(path: PathBuf, link: Arc<AgentLink>) -> io::Result<()> {
    listen(path, MAX_BRIDGES, |stream| {
        let link = Arc::clone(&link);
        // Asked of the operating system BEFORE a byte is read, so nothing
        // the bridge sends can influence the answer.

        async move {
            // A bridge that vanishes or sends garbage only loses its own
            // connection.
            let _ = converse(stream, link).await;
        }
    })
    .await
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Control {
    Hello {
        version: u32,
        agent: String,
        /// The public key the bridge claims, in hex. Claimed, not proved:
        /// the proof is the next message.
        #[serde(default)]
        key: String,
        /// The enrolment code, on a bridge registered with one.
        #[serde(default)]
        token: Option<String>,
    },
    /// The bridge's signature over the nonce we sent.
    Proof {
        signature: String,
    },
    Cancel {
        target: u64,
    },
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
    let Ok(Control::Hello {
        version,
        agent,
        key,
        token,
    }) = serde_json::from_slice(&hello)
    else {
        return Ok(());
    };
    if version != AGENT_PROTOCOL_VERSION {
        let _ = send.send(json!({ "kind": "incompatible_version" }));
        return Ok(());
    }

    // The key is claimed here and proved below. There is no path that
    // skips this: recognising a program by its executable worked only
    // for the one that ships with OpenPtl, and a door only one caller
    // fits is a door that has to be kept working forever. A code makes
    // every application -- bridge, extension, a CLI later -- arrive the
    // same way.
    let challenge = app_identity::nonce();
    let _ = send.send(json!({
        "kind": "challenge",
        "nonce": app_identity::hex(&challenge),
    }));
    let Some(answer) = read_line(&mut input).await? else {
        return Ok(());
    };
    let Ok(Control::Proof { signature }) = serde_json::from_slice(&answer) else {
        return Ok(());
    };
    if !app_identity::proves(&key, &challenge, &signature) {
        // One answer for a key that is not a key, a signature that is
        // not a signature, and a signature by somebody else: to whoever
        // is probing they are the same thing.
        let _ = send.send(json!({ "kind": "unproved_key" }));
        return Ok(());
    }

    // The key is proved. Whether it is KNOWN is another question, and a
    // code is what answers it the first time. Spending one is idempotent
    // from the bridge's side: on later runs the key is already bound and
    // the code is simply not there to spend.
    if let Some(code) = token.as_deref().filter(|code| !code.trim().is_empty()) {
        link.enrol(code, &key);
    }
    let _ = send.send(json!({ "kind": "hello" }));

    // Leaving here, for any reason, brings down what belongs to this bridge.
    let gone = CancelOnDrop::new(CancelToken::new());
    let client = Arc::new(Client {
        id: CLIENTS.fetch_add(1, Ordering::Relaxed),
        agent: harmless(&agent),
        gone: gone.token(),
        key,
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
            let _ = send.send(json!({ "id": id, "error": "Too many requests at the same time." }));
            continue;
        };
        let call = calls.begin(id);
        let (link, client) = (Arc::clone(&link), Arc::clone(&client));
        let (send, calls) = (send.clone(), calls.clone());
        tokio::spawn(async move {
            let _slot = slot;
            let answer = match serde_json::from_value::<Request>(message) {
                Ok(request) => match link.offer_pairing(&client) {
                    Some(refusal) => Err(refusal),
                    None => link.handle(&client, request, call).await,
                },
                Err(_) => Err(Refusal::from("Invalid request.")),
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

/// Requests in progress.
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

/// Cancels what is left when the conversation ends, for any reason.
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
        // Cut off or too large.
        Some(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// Comes from outside and goes to the screen.
fn harmless(name: &str) -> String {
    let kept = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " .-_()".contains(*c));
    let name: String = kept.take(MAX_NAME).collect();
    match name.trim() {
        "" => "Unnamed AI".to_string(),
        name => name.to_string(),
    }
}
