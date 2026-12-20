//! Tests over the real local channel (named pipe or socket) rather than an
//! in-process `Conversation`, plus the server used to try the extension in a
//! real browser. They are split from `tests.rs` because they need an async
//! runtime and a connected client, and share nothing else with those tests.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;

use super::tests::{link_in, PASSWORD};
use super::*;
use crate::libs::browser_link::frame;

/// Over the real channel: a client that sends garbage does not bring the server down.
#[tokio::test]
async fn the_channel_answers_and_survives_garbage() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = channel_path(dir.path());
    let server = tokio::spawn(server::serve(path.clone(), link_in(dir.path())));

    let mut garbage = connect(&path).await;
    garbage
        .write_all(&u32::MAX.to_ne_bytes())
        .await
        .expect("garbage");
    for _ in 0..2 {
        let mut client = connect(&path).await;
        let body = frame(br#"{"v":1,"id":"a","kind":"state"}"#).expect("frame");
        client.write_all(&body).await.expect("request");
        let answer = server::read_request(&mut client).await.expect("answer");
        let answer: Value = serde_json::from_slice(&answer).expect("json");
        assert_eq!(answer["data"]["state"], "not_paired");
    }
    assert!(!server.is_finished());
    server.abort();
}

/// Server for testing the extension in a real browser, with a disposable
/// vault. `OPENPTL_E2E_DIR` is the folder; files in it give the orders:
/// `codigo` confirms the pairing, `trancar` locks and `parar` stops.
#[tokio::test]
#[ignore = "support for testing the extension in a browser"]
async fn e2e_server() {
    let dir = PathBuf::from(std::env::var("OPENPTL_E2E_DIR").expect("OPENPTL_E2E_DIR"));
    let root = dir.join("OpenPtl");
    std::fs::create_dir_all(&root).expect("directory");
    let link = link_in(&root);
    let server = tokio::spawn(server::serve(channel_path(&root), Arc::clone(&link)));
    std::fs::write(dir.join("ready"), "").expect("ready");
    while !dir.join("parar").exists() {
        assert!(!server.is_finished(), "the channel dropped");
        if let Ok(code) = std::fs::read_to_string(dir.join("code")) {
            let outcome = link
                .confirm(&code)
                .map_or_else(|e| e.to_string(), |()| "ok".into());
            std::fs::write(dir.join("confirmado"), outcome).expect("answer");
            let _ = std::fs::remove_file(dir.join("code"));
        }
        if std::fs::remove_file(dir.join("permitir")).is_ok() {
            link.answer_approval(true);
        }
        if std::fs::remove_file(dir.join("verificar")).is_ok() {
            link.presence_verify(&PASSWORD.into());
        }
        if std::fs::remove_file(dir.join("lock")).is_ok() {
            link.vault().expect("vault").lock();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server.abort();
}

#[cfg(windows)]
type Client = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type Client = tokio::net::UnixStream;

async fn connect(path: &Path) -> Client {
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
    panic!("the channel did not open");
}
