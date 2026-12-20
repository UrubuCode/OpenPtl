//! SSH session: handshake, host verification and authentication.
//!
//! Host key verification happens INSIDE the handler, against the decrypted
//! list the caller hands over — there is no `known_hosts` file anywhere on
//! this path.
//!
//! An unknown host, or one with a changed key, tears the handshake down and
//! returns `ConnectError::HostNotTrusted`, which carries what the interface
//! needs to ask for confirmation. The user confirms, the record goes into the
//! vault, and the connection is tried again. Holding the handshake open while
//! waiting for the answer would be closer to OpenSSH, but it would need an
//! asynchronous rendezvous between the handler and the interface to gain
//! little: reconnecting costs one handshake.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use russh::client::{self, Handle};
use russh::keys::PublicKey;
use russh::Disconnect;
use tokio::net::TcpStream;

use super::progress::{silent, Report, Stage};
use super::verify::{preferred_key_types, verify_host_key, HostVerdict};
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionOptions, SecretString};

/// A host that needs the user's confirmation.
///
/// `changed` separates "never seen this server" from "this server had another
/// key", which the interface is obliged to show in different ways.
#[derive(Debug)]
pub struct UntrustedHost {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub known_fingerprint: Option<String>,
    pub changed: bool,
    /// The presented key, ready to become a record if the user accepts.
    pub presented: TrustedHost,
}

/// Why the connection did not go ahead.
///
/// The host variant goes in a `Box`: it is by far the largest, and the happy
/// path should not pay for the size of the error case.
#[derive(Debug)]
pub enum ConnectError {
    HostNotTrusted(Box<UntrustedHost>),
    /// The key is marked as revoked. Nothing is asked.
    HostRevoked {
        host: String,
    },
    /// Network, authentication, or anything else.
    Failed(anyhow::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::HostNotTrusted(detail) => {
                if detail.changed {
                    write!(f, "The key of {} has changed", detail.host)
                } else {
                    write!(f, "Host {} is not confirmed yet", detail.host)
                }
            }
            ConnectError::HostRevoked { host, .. } => {
                write!(f, "The key of {} is revoked in your vault", host)
            }
            ConnectError::Failed(error) => write!(f, "{}", error),
        }
    }
}

impl From<anyhow::Error> for ConnectError {
    fn from(error: anyhow::Error) -> Self {
        ConnectError::Failed(error)
    }
}

/// What the handler decided about the server's key.
///
/// It lives outside the handler because `connect` consumes the handler: the
/// verdict has to survive the end of the handshake to become an error with
/// context.
#[derive(Debug, Default)]
struct HostOutcome {
    verdict: Option<HostVerdict>,
    presented: Option<PublicKey>,
}

struct SessionHandler {
    hosts: Vec<TrustedHost>,
    host: String,
    port: u16,
    outcome: Arc<std::sync::Mutex<HostOutcome>>,
}

impl client::Handler for SessionHandler {
    type Error = russh::Error;

    /// russh has already checked the key exchange signature by the time this is
    /// reached: the only question is whether THIS key belongs to who we say we
    /// want to talk to.
    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // A host certificate and a raw key are different things, and accepting a
        // certificate as if it were a key was once a vulnerability in russh. Only
        // the raw key is considered here; certificates are not supported yet.
        let russh::keys::PublicKeyOrCertificate::PublicKey {
            key: server_public_key,
            ..
        } = server_public_key
        else {
            return Ok(false);
        };

        let verdict = verify_host_key(&self.hosts, &self.host, self.port, server_public_key);
        let trusted = matches!(verdict, HostVerdict::Trusted);

        if let Ok(mut slot) = self.outcome.lock() {
            slot.verdict = Some(verdict);
            slot.presented = Some(server_public_key.clone());
        }

        Ok(trusted)
    }
}

/// A live session.
pub struct SshSession {
    handle: Handle<SessionHandler>,
    settings: SessionSettings,
}

/// What the session does once it is up, taken from the connection's settings.
#[derive(Debug, Clone, Default)]
pub struct SessionSettings {
    /// Empty keeps the build's own `TERM`.
    pub terminal_type: String,
    /// Asked of the server before the shell. A server may refuse any of them.
    pub environment: Vec<(String, String)>,
    /// Typed into the shell once it is open.
    pub command_on_connect: String,
    /// Where the file browser starts. Empty means the server's own start.
    pub start_directory: String,
}

/// The `TERM` this build has always asked for.
const DEFAULT_TERM: &str = "xterm-256color";

/// Where to connect and as whom.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub username: &'a str,
}

/// How to authenticate.
pub enum Credential {
    Password(SecretString),
    /// Private key as text, as it comes from the vault, with the passphrase if any.
    PrivateKey {
        key: SecretString,
        passphrase: Option<SecretString>,
        /// The public key, which may be a certificate.
        public: Option<String>,
    },
}

const GREETING_LIMIT: Duration = Duration::from_secs(20);

async fn reach(host: &str, port: u16, limit: Duration, report: Report<'_>) -> Result<TcpStream> {
    report(
        Stage::Reach,
        crate::lang::tr_args("Looking up {}", &[&host]),
    );
    let found = tokio::net::lookup_host((host, port)).await;
    let found: Vec<_> = found
        .map_err(|_| anyhow!("The address {host} was not found"))?
        .collect();
    let mut reason = format!("The address {host} was not found");
    for address in found {
        report(
            Stage::Reach,
            crate::lang::tr_args("Opening {}", &[&address]),
        );
        reason = match tokio::time::timeout(limit, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                report(Stage::Reach, crate::lang::tr("The server answered"));
                return Ok(stream);
            }
            Err(_) => "The server did not answer".into(),
            Ok(Err(error)) => match error.kind() {
                ErrorKind::ConnectionRefused => {
                    format!("Port {port} is closed: there is no SSH on it")
                }
                ErrorKind::TimedOut => "The server did not answer".into(),
                _ => format!("Could not reach the server: {error}"),
            },
        };
    }
    Err(anyhow!(reason))
}

impl SshSession {
    /// Opens the connection, verifies the host and authenticates.
    pub async fn connect(
        host: &str,
        port: u16,
        username: &str,
        credential: Credential,
        hosts: &[TrustedHost],
    ) -> std::result::Result<Self, ConnectError> {
        Self::connect_with(host, port, username, credential, hosts, &silent).await
    }

    /// The same, reporting each step.
    pub async fn connect_with(
        host: &str,
        port: u16,
        username: &str,
        credential: Credential,
        hosts: &[TrustedHost],
        report: Report<'_>,
    ) -> std::result::Result<Self, ConnectError> {
        let options = ConnectionOptions::default();
        let session = SessionSettings::default();
        Self::connect_configured(
            Target {
                host,
                port,
                username,
            },
            credential,
            hosts,
            &options,
            session,
            report,
        )
        .await
    }

    /// The same, with the connection's stored settings applied.
    pub async fn connect_configured(
        target: Target<'_>,
        credential: Credential,
        hosts: &[TrustedHost],
        options: &ConnectionOptions,
        settings: SessionSettings,
        report: Report<'_>,
    ) -> std::result::Result<Self, ConnectError> {
        let Target {
            host,
            port,
            username,
        } = target;
        let known_types = preferred_key_types(hosts, host, port);
        let config = Arc::new(super::options::client_config(options, &known_types));

        let outcome = Arc::new(std::sync::Mutex::new(HostOutcome::default()));
        let handler = SessionHandler {
            hosts: hosts.to_vec(),
            host: host.to_string(),
            port,
            outcome: Arc::clone(&outcome),
        };

        let stream = reach(host, port, super::options::reach_limit(options), report).await?;
        if config.nodelay {
            let _ = stream.set_nodelay(true);
        }
        report(
            Stage::Identity,
            crate::lang::tr("Negotiating the secure connection"),
        );
        let greeting = client::connect_stream(config, stream, handler);
        let connected = tokio::time::timeout(GREETING_LIMIT, greeting)
            .await
            .map_err(|_| anyhow!("The port opened, but the server did not answer as SSH"))?;

        // The verdict matters more than the error: a handshake refused because of
        // an unknown host is not a network failure, and the interface needs the
        // difference.
        let verdict = outcome.lock().ok().and_then(|slot| slot.verdict.clone());
        let presented = outcome.lock().ok().and_then(|slot| slot.presented.clone());

        if let Some(key) = &presented {
            let print = key.fingerprint(russh::keys::HashAlg::Sha256);
            let algorithm = key.algorithm();
            let text = match verdict {
                Some(HostVerdict::Trusted) => {
                    crate::lang::tr_args("Identity verified: {} {}", &[&algorithm, &print])
                }
                _ => crate::lang::tr_args("Identity presented: {} {}", &[&algorithm, &print]),
            };
            report(Stage::Identity, text);
        }

        match verdict {
            Some(HostVerdict::Revoked { .. }) => {
                return Err(ConnectError::HostRevoked {
                    host: host.to_string(),
                })
            }
            Some(HostVerdict::Unknown { fingerprint })
            | Some(HostVerdict::Changed { fingerprint, .. })
                if presented.is_some() =>
            {
                let key = presented.expect("present by the guard");
                let known_fingerprint = match outcome.lock().ok().and_then(|s| s.verdict.clone()) {
                    Some(HostVerdict::Changed {
                        known_fingerprint, ..
                    }) => Some(known_fingerprint),
                    _ => None,
                };
                return Err(ConnectError::HostNotTrusted(Box::new(UntrustedHost {
                    host: host.to_string(),
                    port,
                    key_type: key.algorithm().to_string(),
                    fingerprint,
                    changed: known_fingerprint.is_some(),
                    known_fingerprint,
                    presented: super::verify::trusted_from(host, port, &key),
                })));
            }
            _ => {}
        }

        let mut handle = connected
            .map_err(|error| ConnectError::Failed(anyhow!("Failed to connect: {}", error)))?;

        super::auth::enter(&mut handle, username, credential, options, report).await?;
        Ok(Self { handle, settings })
    }

    pub(super) async fn open_channel(&self) -> Result<russh::Channel<client::Msg>> {
        let opened = self.handle.channel_open_session().await;
        opened.context("Failed to open the session channel")
    }

    /// Opens a shell with a remote PTY.
    ///
    /// The PTY is on the server side, requested through the channel: in an SSH
    /// session there is no local PTY to create.
    pub async fn open_shell(&self, cols: u32, rows: u32) -> Result<russh::Channel<client::Msg>> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open the session channel")?;

        let term = match self.settings.terminal_type.trim() {
            "" => DEFAULT_TERM,
            chosen => chosen,
        };
        channel
            .request_pty(false, term, cols, rows, 0, 0, &[])
            .await
            .context("Failed to request the remote PTY")?;
        // Without a reply: a server that does not list the name in `AcceptEnv`
        // ignores it, and that is its decision, not a failure of ours.
        for (name, value) in &self.settings.environment {
            let _ = channel.set_env(false, name.as_str(), value.as_str()).await;
        }
        channel
            .request_shell(true)
            .await
            .context("Failed to open the shell")?;
        let command = self.settings.command_on_connect.trim_end();
        if !command.is_empty() {
            let line = format!("{command}\n");
            channel
                .data(line.as_bytes())
                .await
                .context("Failed to send the command for connecting")?;
        }

        Ok(channel)
    }

    /// Opens the SFTP subsystem over the SAME connection.
    pub async fn open_sftp(&self) -> Result<russh_sftp::client::SftpSession> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Failed to open the channel for SFTP")?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .context("The server did not accept the SFTP subsystem")?;

        russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .context("Failed to start the SFTP session")
    }

    /// Where the file browser opens; empty leaves it to the server.
    pub fn start_directory(&self) -> &str {
        self.settings.start_directory.trim()
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn disconnect(&self) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
    }
}
