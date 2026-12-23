//! `openptl mcp`: the bridge the AI starts and talks to over stdin and stdout.
//!
//! It only translates MCP into the open OpenPtl's channel. It opens no window,
//! takes no instance lock and reads no vault. Nothing but protocol may reach
//! stdout.

mod app;
mod identity;
mod organize;
mod protocol;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::libs::browser_link::agent_channel_path;
use crate::libs::cancel::CancelToken;
use app::App;

pub fn run(token: Option<String>) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let input = BufReader::new(tokio::io::stdin());
    let served = runtime.block_on(serve(
        input,
        tokio::io::stdout(),
        || async {
            let root = storage_root().ok_or(io::ErrorKind::NotFound)?;
            app::dial(&agent_channel_path(&root)).await
        },
        token,
    ));
    // A stdin read still pending must not hold up the exit.
    runtime.shutdown_background();
    Ok(served?)
}

/// The same directory `VaultRegistry` uses; only the path matters here.
fn storage_root() -> Option<PathBuf> {
    // To test with a throwaway vault.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
        return Some(PathBuf::from(dir).join("OpenPtl"));
    }
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.data_dir().join("OpenPtl"))
}

/// Requests in flight, by the id the AI gave.
type Calls = Arc<Mutex<HashMap<String, CancelToken>>>;

/// Serves until the AI closes the input. Leaving closes the channel, and with
/// it the application ends this AI's connections.
async fn serve<S, F>(
    input: impl AsyncBufRead + Unpin,
    mut output: impl AsyncWrite + Unpin + Send + 'static,
    dial: impl Fn() -> F + Send + Sync + 'static,
    token: Option<String>,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
    F: Future<Output = io::Result<S>> + Send,
{
    let (send, mut outbox) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        while let Some(message) = outbox.recv().await {
            let line = format!("{message}\n");
            if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
                return;
            }
        }
    });

    let app = Arc::new(App::new(dial, token));
    let calls = Calls::default();
    let mut lines = input.lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            let _ = send.send(protocol::error(
                &Value::Null,
                protocol::PARSE_ERROR,
                "Invalid JSON",
            ));
            continue;
        };
        let method = message["method"].as_str().unwrap_or_default();
        let params = &message["params"];
        // No id means a notification, and a notification has no reply.
        let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
            if method == "notifications/cancelled" {
                let found = lock(&calls).remove(&params["requestId"].to_string());
                if let Some(call) = found {
                    call.cancel();
                }
            }
            continue;
        };
        let answer = match method {
            "initialize" => {
                app.introduce(&params["clientInfo"]);
                protocol::result(&id, protocol::initialize(params))
            }
            "ping" => protocol::result(&id, json!({})),
            "tools/list" => protocol::result(&id, protocol::tools()),
            "tools/call" => {
                let tool = params["name"].as_str().unwrap_or_default().to_string();
                let Some(request) = protocol::to_app(&tool, &params["arguments"]) else {
                    let text = format!("Unknown tool: {tool}");
                    let _ = send.send(protocol::error(&id, protocol::INVALID_PARAMS, &text));
                    continue;
                };
                let call = CancelToken::new();
                lock(&calls).insert(id.to_string(), call.clone());
                let (app, calls, send) = (Arc::clone(&app), Arc::clone(&calls), send.clone());
                tokio::spawn(async move {
                    let outcome = app.ask(request, &call).await;
                    lock(&calls).remove(&id.to_string());
                    // Cancelled: the spec says not to reply.
                    let Some(outcome) = outcome else { return };
                    let outcome = outcome.map(|data| protocol::to_text(&tool, &data));
                    let _ = send.send(protocol::result(&id, protocol::tool_result(outcome)));
                });
                continue;
            }
            _ => protocol::error(&id, protocol::METHOD_NOT_FOUND, "Unknown method"),
        };
        let _ = send.send(answer);
    }
    for (_, call) in lock(&calls).drain() {
        call.cancel();
    }
    app.close();
    // What was already ready still goes out.
    drop(send);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), writer).await;
    Ok(())
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|broken| broken.into_inner())
}
