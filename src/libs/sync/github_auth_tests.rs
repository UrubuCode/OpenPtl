//! O fluxo de dispositivo sem o GitHub: as decisões puras e a espera, com um
//! servidor local de uma resposta só para conferir o que é enviado.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use reqwest::Client;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::github_auth::{
    classify, exchange_refresh_token, next_interval, poll_token, request_device_code,
    wait_for_grant, Endpoints, Poll, TokenReply,
};
use crate::libs::cancel::CancelToken;

const TICK: Duration = Duration::from_millis(5);
const LONG: Duration = Duration::from_secs(30);

fn reply(json: &str) -> Poll {
    classify(serde_json::from_str::<TokenReply>(json).expect("resposta"))
}

fn granted() -> Poll {
    reply(
        r#"{"access_token":"ghu_a","expires_in":28800,"refresh_token":"ghr_b","refresh_token_expires_in":15897600,"token_type":"bearer","scope":""}"#,
    )
}

/// Atende uma requisição com `body` e devolve o que recebeu.
async fn one_shot(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("porta");
    let address = format!("http://{}", listener.local_addr().expect("endereco"));
    let received = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("conexao");
        let mut raw = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).await.expect("leitura");
            raw.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&raw).to_string();
            let Some((head, sent)) = text.split_once("\r\n\r\n") else {
                continue;
            };
            let length = head
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| {
                    line.strip_prefix("content-length:")?
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(0);
            if sent.len() >= length || read == 0 {
                break;
            }
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(response.as_bytes())
            .await
            .expect("resposta");
        let _ = stream.shutdown().await;
        String::from_utf8_lossy(&raw).to_string()
    });
    (address, received)
}

fn endpoints(address: &str) -> Endpoints {
    Endpoints {
        client_id: "Iv23-teste".to_string(),
        device_code_url: format!("{address}/login/device/code"),
        token_url: format!("{address}/login/oauth/access_token"),
    }
}

#[test]
fn login_is_refused_while_the_app_is_not_registered() {
    for (client_id, install_url) in [
        ("", ""),
        ("Iv23-teste", ""),
        ("  ", "https://github.com/apps/x"),
    ] {
        let message = match Endpoints::from_app(client_id, install_url) {
            Ok(_) => panic!("configuracao incompleta nao pode liberar o login"),
            Err(error) => error.to_string(),
        };
        assert!(message.contains("não foi registrado"), "{message}");
    }
    assert!(Endpoints::from_app("Iv23-teste", "https://github.com/apps/x").is_ok());
}

/// Enquanto as constantes estiverem vazias, a versão publicada recusa o login.
#[test]
fn the_shipped_configuration_matches_the_constants() {
    let registered = !crate::constants::GITHUB_APP_CLIENT_ID.trim().is_empty()
        && !crate::constants::GITHUB_APP_INSTALL_URL.trim().is_empty();
    assert_eq!(Endpoints::official().is_ok(), registered);
}

#[test]
fn replies_are_classified_by_their_error_name() {
    assert!(matches!(
        reply(r#"{"error":"authorization_pending"}"#),
        Poll::Pending
    ));
    assert!(matches!(
        reply(r#"{"error":"slow_down","interval":10}"#),
        Poll::SlowDown(Some(10))
    ));
    match granted() {
        Poll::Granted(tokens) => {
            assert_eq!(tokens.access_token.as_str(), "ghu_a");
            assert_eq!(tokens.expires_in, Some(Duration::from_secs(28800)));
            assert_eq!(
                tokens.refresh_token.as_deref().map(String::as_str),
                Some("ghr_b")
            );
        }
        _ => panic!("deveria conceder"),
    }
    for name in [
        "expired_token",
        "access_denied",
        "bad_refresh_token",
        "qualquer_outro",
    ] {
        let Poll::Failed(reason) = reply(&format!(r#"{{"error":"{name}"}}"#)) else {
            panic!("{name} deveria falhar");
        };
        assert!(!reason.is_empty());
        assert!(
            !reason.contains("qualquer_outro"),
            "erro desconhecido nao e repetido"
        );
    }
}

#[test]
fn slow_down_always_widens_the_interval() {
    let five = Duration::from_secs(5);
    assert_eq!(next_interval(five, None), Duration::from_secs(10));
    assert_eq!(next_interval(five, Some(30)), Duration::from_secs(30));
    assert_eq!(
        next_interval(five, Some(1)),
        Duration::from_secs(10),
        "nunca abaixo do passo da RFC"
    );
}

#[tokio::test]
async fn the_wait_ends_when_the_user_confirms() {
    let polls = AtomicUsize::new(0);
    let tokens = wait_for_grant(&CancelToken::new(), TICK, LONG, || async {
        Ok(match polls.fetch_add(1, Ordering::SeqCst) {
            0 | 1 => Poll::Pending,
            _ => granted(),
        })
    })
    .await
    .expect("espera")
    .expect("confirmado");

    assert_eq!(tokens.access_token.as_str(), "ghu_a");
    assert_eq!(polls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn slow_down_delays_the_next_poll() {
    let polls = AtomicUsize::new(0);
    let cancel = CancelToken::new();
    let wait = wait_for_grant(&cancel, TICK, LONG, || async {
        polls.fetch_add(1, Ordering::SeqCst);
        Ok(Poll::SlowDown(None))
    });

    // Depois do primeiro `slow_down` o intervalo passa de 5 s: em 200 ms só
    // uma consulta pode ter acontecido.
    assert!(tokio::time::timeout(Duration::from_millis(200), wait)
        .await
        .is_err());
    assert_eq!(polls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancelling_stops_the_wait_without_polling() {
    let cancel = CancelToken::new();
    let polls = AtomicUsize::new(0);
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        stopper.cancel();
    });

    let outcome = wait_for_grant(&cancel, LONG, LONG, || async {
        polls.fetch_add(1, Ordering::SeqCst);
        Ok(Poll::Pending)
    })
    .await
    .expect("espera");

    assert!(outcome.is_none());
    assert_eq!(polls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_denied_or_expired_login_fails() {
    let denied = wait_for_grant(&CancelToken::new(), TICK, LONG, || async {
        Ok(reply(r#"{"error":"access_denied"}"#))
    })
    .await;
    assert!(denied.is_err());

    let expired = wait_for_grant(&CancelToken::new(), TICK, Duration::ZERO, || async {
        Ok(Poll::Pending)
    })
    .await;
    assert!(expired.is_err(), "o codigo vencido encerra a espera");
}

#[tokio::test]
async fn a_network_blip_is_tolerated_but_not_forever() {
    let polls = AtomicUsize::new(0);
    let recovered = wait_for_grant(&CancelToken::new(), TICK, LONG, || async {
        match polls.fetch_add(1, Ordering::SeqCst) {
            0 => Err(anyhow::anyhow!("rede")),
            _ => Ok(granted()),
        }
    })
    .await;
    assert!(matches!(recovered, Ok(Some(_))));

    let down = wait_for_grant(&CancelToken::new(), TICK, LONG, || async {
        Err(anyhow::anyhow!("rede"))
    })
    .await;
    assert!(down.is_err());
}

#[tokio::test]
async fn the_device_code_request_sends_only_the_client_id() {
    let (address, received) = one_shot(
        r#"{"device_code":"dc-1","user_code":"WDJB-MJHT","verification_uri":"https://github.com/login/device","expires_in":900,"interval":5}"#,
    )
    .await;

    let code = request_device_code(&Client::new(), &endpoints(&address))
        .await
        .expect("codigo");
    let request = received.await.expect("requisicao");

    assert_eq!(code.user_code, "WDJB-MJHT");
    assert_eq!(code.interval, Some(5));
    assert!(request.starts_with("POST /login/device/code "));
    assert!(request
        .to_ascii_lowercase()
        .contains("accept: application/json"));
    assert!(request.ends_with("client_id=Iv23-teste"));
}

#[tokio::test]
async fn polling_and_refreshing_use_the_right_grants() {
    let (address, received) = one_shot(r#"{"error":"authorization_pending"}"#).await;
    let poll = poll_token(&Client::new(), &endpoints(&address), "dc-1")
        .await
        .expect("consulta");
    let request = received.await.expect("requisicao");
    assert!(matches!(poll, Poll::Pending));
    assert!(request.contains("device_code=dc-1"));
    assert!(request.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"));
    assert!(!request.contains("client_secret"));

    let (address, received) =
        one_shot(r#"{"access_token":"ghu_n","expires_in":28800,"refresh_token":"ghr_n"}"#).await;
    let renewed = exchange_refresh_token(&Client::new(), &endpoints(&address), "ghr_velho")
        .await
        .expect("renovacao");
    let request = received.await.expect("requisicao");
    assert!(matches!(renewed, Poll::Granted(_)));
    assert!(request.contains("grant_type=refresh_token"));
    assert!(request.contains("refresh_token=ghr_velho"));
}
