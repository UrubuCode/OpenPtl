//! A fake SSH server, on `127.0.0.1` and a random port.

use std::sync::{Arc, Mutex};

use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};

use super::keygen::{generate, KeyAlgorithm};
use super::verify::trusted_from;
use super::{Credential, SshSession};
use crate::libs::known_hosts::TrustedHost;

pub const USER: &str = "maria";
pub const PASSWORD: &str = "senha-do-servidor";

pub struct TestServer {
    pub port: u16,
    pub host_key: TrustedHost,
    commands: Arc<Mutex<Vec<String>>>,
    clients: Arc<Mutex<Vec<server::Handle>>>,
}

impl TestServer {
    pub async fn start() -> Self {
        let key = generate(KeyAlgorithm::Ed25519, "test", None).expect("key");
        let key = russh::keys::decode_secret_key(key.private_key.expose(), None).expect("read");
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("port");
        let port = listener.local_addr().expect("address").port();
        let host_key = trusted_from("127.0.0.1", port, key.public_key());
        let config = Arc::new(server::Config {
            keys: vec![key],
            auth_rejection_time: std::time::Duration::from_millis(10),
            ..Default::default()
        });
        let commands = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&commands);
        let clients: Arc<Mutex<Vec<server::Handle>>> = Default::default();
        let joined = Arc::clone(&clients);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = Handler(Arc::clone(&seen));
                let config = Arc::clone(&config);
                let joined = Arc::clone(&joined);
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, stream, handler).await {
                        joined.lock().expect("clients").push(running.handle());
                        let _ = running.await;
                    }
                });
            }
        });
        Self {
            port,
            host_key,
            commands,
            clients,
        }
    }

    /// Like a server that restarts.
    pub async fn drop_all(&self) {
        let clients = std::mem::take(&mut *self.clients.lock().expect("clients"));
        for client in clients {
            let reason = russh::Disconnect::ByApplication;
            let _ = client
                .disconnect(reason, "reiniciando".into(), "pt".into())
                .await;
        }
    }

    pub async fn session(&self) -> SshSession {
        let credential = Credential::Password(PASSWORD.into());
        let hosts = std::slice::from_ref(&self.host_key);
        SshSession::connect("127.0.0.1", self.port, USER, credential, hosts)
            .await
            .unwrap_or_else(|error| panic!("connect: {error}"))
    }

    pub fn commands(&self) -> Vec<String> {
        self.commands.lock().expect("commands").clone()
    }

    /// Waits for the command to arrive.
    pub async fn received(&self, command: &str) {
        while !self.commands().iter().any(|seen| seen == command) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }
}

/// The authority the server trusts.
pub fn authority() -> russh::keys::PrivateKey {
    russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[5; 32]).into()
}

struct Handler(Arc<Mutex<Vec<String>>>);

impl server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if (user, password) == (USER, PASSWORD) {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    /// Only a certificate signed by `authority`.
    async fn auth_openssh_certificate(
        &mut self,
        user: &str,
        certificate: &russh::keys::Certificate,
    ) -> Result<Auth, Self::Error> {
        let known = certificate.signature_key() == authority().public_key().key_data();
        Ok(if known && user == USER {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    /// `derrubar` closes the connection; `misto` answers and exits with 3; `parado` never ends; `enxurrada` writes
    /// without stopping; `gotas` writes bit by bit; anything else returns the command itself.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(data).into_owned();
        self.0.lock().expect("commands").push(command.clone());
        session.channel_success(channel)?;
        let (text, code) = match command.as_str() {
            "parado" => return Ok(()),
            "derrubar" => return Err(russh::Error::Disconnect),
            "enxurrada" => {
                let handle = session.handle();
                tokio::spawn(async move {
                    while handle.data(channel, vec![b'x'; 32 * 1024]).await.is_ok() {}
                });
                return Ok(());
            }
            "gotas" => {
                let handle = session.handle();
                tokio::spawn(async move {
                    for n in 1..=8 {
                        let line = format!("linha {n} de 8, chegando aos poucos\n");
                        let _ = handle.data(channel, line.into_bytes()).await;
                        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    }
                    let _ = handle.exit_status_request(channel, 0).await;
                    let _ = handle.close(channel).await;
                });
                return Ok(());
            }
            "misto" => {
                session.extended_data(channel, 1, b"erro".to_vec())?;
                ("saida", 3)
            }
            other => (other, 0),
        };
        session.data(channel, text.as_bytes().to_vec())?;
        session.exit_status_request(channel, code)?;
        session.eof(channel)?;
        session.close(channel)
    }
}
