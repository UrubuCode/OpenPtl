//! `openptl mcp`: a ponte que a IA inicia e com quem fala por stdin e stdout.
//!
//! Só traduz MCP para o canal do OpenPtl aberto. Não abre janela, não pega a
//! trava de instância e não lê o cofre. Em stdout só pode sair protocolo.

mod app;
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

pub fn run() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let input = BufReader::new(tokio::io::stdin());
    let served = runtime.block_on(serve(input, tokio::io::stdout(), || async {
        let root = storage_root().ok_or(io::ErrorKind::NotFound)?;
        app::dial(&agent_channel_path(&root)).await
    }));
    // Uma leitura de stdin ainda pendente não pode segurar a saída.
    runtime.shutdown_background();
    Ok(served?)
}

/// O mesmo diretório que o `VaultRegistry` usa; aqui só o caminho interessa.
fn storage_root() -> Option<PathBuf> {
    // Para testar com um cofre descartável.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
        return Some(PathBuf::from(dir).join("OpenPtl"));
    }
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.data_dir().join("OpenPtl"))
}

/// Pedidos em andamento, pelo id que a IA deu.
type Calls = Arc<Mutex<HashMap<String, CancelToken>>>;

/// Atende até a IA fechar a entrada. Sair fecha o canal, e com ele o aplicativo
/// encerra as conexões desta IA.
async fn serve<S, F>(
    input: impl AsyncBufRead + Unpin,
    mut output: impl AsyncWrite + Unpin + Send + 'static,
    dial: impl Fn() -> F + Send + Sync + 'static,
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

    let app = Arc::new(App::new(dial));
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
                "JSON inválido",
            ));
            continue;
        };
        let method = message["method"].as_str().unwrap_or_default();
        let params = &message["params"];
        // Sem id é aviso, e aviso não tem resposta.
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
                    let text = format!("Ferramenta desconhecida: {tool}");
                    let _ = send.send(protocol::error(&id, protocol::INVALID_PARAMS, &text));
                    continue;
                };
                let call = CancelToken::new();
                lock(&calls).insert(id.to_string(), call.clone());
                let (app, calls, send) = (Arc::clone(&app), Arc::clone(&calls), send.clone());
                tokio::spawn(async move {
                    let outcome = app.ask(request, &call).await;
                    lock(&calls).remove(&id.to_string());
                    // Cancelado: a norma manda não responder.
                    let Some(outcome) = outcome else { return };
                    let outcome = outcome.map(|data| protocol::to_text(&tool, &data));
                    let _ = send.send(protocol::result(&id, protocol::tool_result(outcome)));
                });
                continue;
            }
            _ => protocol::error(&id, protocol::METHOD_NOT_FOUND, "Método desconhecido"),
        };
        let _ = send.send(answer);
    }
    for (_, call) in lock(&calls).drain() {
        call.cancel();
    }
    app.close();
    // O que já estava pronto ainda sai.
    drop(send);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), writer).await;
    Ok(())
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|broken| broken.into_inner())
}
