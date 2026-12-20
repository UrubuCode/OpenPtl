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

pub(super) use super::attempt::{
    ConnectError, Credential, SessionSettings, Target, UntrustedHost, DEFAULT_TERM,
};
use super::progress::{silent, Report, Said, Stage};
use super::verify::{preferred_key_types, verify_host_key, HostVerdict};
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::ConnectionOptions;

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
    /// Remote tunnels this session asked the server for.
    routes: Arc<super::forward::Routes>,
    /// The jump session this one runs over: held here so it closes exactly
    /// when this session's task ends.
    _via: Option<Arc<SshSession>>,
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

    /// The server opens a channel for a connection to a remote tunnel. Only a
    /// port WE asked for is served; anything else is refused by dropping the
    /// reply, which russh turns into a rejection.
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        match self.routes.route_for(connected_port) {
            Some(route) => {
                reply.accept().await;
                route.deliver(channel);
            }
            None => drop(reply),
        }
        Ok(())
    }
}

/// A live session.
pub struct SshSession {
    handle: Arc<Handle<SessionHandler>>,
    tunnels: super::forward::Tunnels,
    settings: SessionSettings,
    /// How the SFTP subsystem is tuned, from the connection's settings.
    sftp_config: russh_sftp::client::Config,
    /// The SFTP start directory the person chose; empty defers to `settings`.
    sftp_start: String,
}

const GREETING_LIMIT: Duration = Duration::from_secs(20);

pub(super) async fn reach(
    host: &str,
    port: u16,
    limit: Duration,
    report: Report<'_>,
) -> Result<TcpStream> {
    report(Stage::Reach, Said::tr_args("Looking up {}", &[&host]));
    let found = tokio::net::lookup_host((host, port)).await;
    let found: Vec<_> = found
        .map_err(|_| anyhow!("The address {host} was not found"))?
        .collect();
    let mut reason = format!("The address {host} was not found");
    for address in found {
        report(Stage::Reach, Said::tr_args("Opening {}", &[&address]));
        reason = match tokio::time::timeout(limit, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                report(Stage::Reach, Said::tr("The server answered"));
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
        let stream = super::proxy::open_stream(target.host, target.port, options, report).await?;
        let link = super::proxy::Link { stream, via: None };
        Self::connect_on(link, target, credential, hosts, options, settings, report).await
    }

    /// Everything after the stream exists: handshake, host check, sign-in.
    pub(super) async fn connect_on(
        link: super::proxy::Link,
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

        let tunnels = super::forward::Tunnels::new();
        let outcome = Arc::new(std::sync::Mutex::new(HostOutcome::default()));
        let handler = SessionHandler {
            hosts: hosts.to_vec(),
            host: host.to_string(),
            port,
            outcome: Arc::clone(&outcome),
            routes: tunnels.routes(),
            _via: link.via,
        };

        let stream = link.stream;
        report(
            Stage::Identity,
            Said::tr("Negotiating the secure connection"),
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
                    Said::tr_args("Identity verified: {} {}", &[&algorithm, &print])
                }
                _ => Said::tr_args("Identity presented: {} {}", &[&algorithm, &print]),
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
        let handle = Arc::new(handle);
        for forward in &options.forwards {
            tunnels.start(Arc::clone(&handle), forward).await;
        }
        Ok(Self {
            handle,
            tunnels,
            settings,
            sftp_config: options.sftp_config(),
            sftp_start: options.sftp_start_directory.trim().to_string(),
        })
    }

    /// A `direct-tcpip` channel to `host:port`, as a stream another session
    /// can run over. The destination is resolved by THIS session's server.
    pub(super) async fn open_tunnel(
        &self,
        host: &str,
        port: u16,
    ) -> Result<super::proxy::BoxedWire> {
        let channel = self
            .handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0)
            .await
            .map_err(|_| anyhow!("The jump host refused to open a connection to {host}:{port}"))?;
        Ok(Box::new(channel.into_stream()))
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

        russh_sftp::client::SftpSession::new_with_config(
            channel.into_stream(),
            self.sftp_config.clone(),
        )
        .await
        .context("Failed to start the SFTP session")
    }

    /// Where the file browser opens; empty leaves it to the server.
    pub fn start_directory(&self) -> &str {
        if self.sftp_start.is_empty() {
            self.settings.start_directory.trim()
        } else {
            &self.sftp_start
        }
    }

    /// Opens or closes one tunnel to match `forward`, without touching the
    /// rest of the session.
    pub async fn set_forward(&self, forward: &crate::libs::models::Forward) {
        self.tunnels.start(Arc::clone(&self.handle), forward).await;
    }

    pub async fn stop_forward(&self, id: &str) {
        self.tunnels.stop(id).await;
    }

    /// Stops every tunnel at once, for the vault lock.
    pub fn stop_forwards(&self) {
        self.tunnels.stop_all();
    }

    pub fn forward_status(&self) -> Vec<super::forward::TunnelStatus> {
        self.tunnels.status()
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
