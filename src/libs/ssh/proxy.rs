//! Reaching a server that cannot be reached directly: an HTTP proxy, a SOCKS5
//! proxy, or another saved SSH connection used as a jump host.
//!
//! Every way in ends in the same thing — a byte stream that russh then speaks
//! SSH over — so the rest of the connect path does not know which one it got.
//! The jump host is the interesting case: it is a full SSH session of its own,
//! with its own credential and its own host-key check, and the second session
//! runs inside a `direct-tcpip` channel of the first.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use super::handshake::{authority, http_connect, socks5_connect};
use super::progress::{Report, Stage};
use super::session::{ConnectError, Credential, SessionSettings, SshSession, Target};
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionOptions, Proxy, ProxyKind};

/// How many jump hosts a chain may hold before it is refused.
pub const MAX_JUMPS: usize = 5;

const HANDSHAKE_LIMIT: Duration = Duration::from_secs(20);

/// Anything russh can speak over.
pub trait Wire: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Wire for T {}

pub type BoxedWire = Box<dyn Wire>;

/// A stream, plus the sessions that must stay open while it is used.
///
/// The jump session is held by the handler of the session that runs over it,
/// so it closes when that session's task ends and never earlier or later.
pub struct Link {
    pub stream: BoxedWire,
    pub via: Option<Arc<SshSession>>,
}

/// One connection of a chain, with what it needs to sign in, read now.
pub struct Hop {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub credential: Credential,
    pub options: ConnectionOptions,
}

// -- Chain ------------------------------------------------------------------

/// The ids of the jump connections, in the order they are connected.
///
/// `next_jump(id)` answers which connection `id` jumps through, if any. The
/// walk is bounded and remembers where it has been: the vault may hold a loop
/// that arrived by sync, and following it would never end.
pub fn chain(
    start: &str,
    next_jump: impl Fn(&str) -> Result<Option<String>>,
) -> Result<Vec<String>> {
    let mut seen = vec![start.to_string()];
    let mut found = Vec::new();
    let mut current = start.to_string();
    while let Some(next) = next_jump(&current)? {
        if seen.contains(&next) {
            bail!(crate::lang::tr(
                "The jump hosts of this connection loop back on themselves"
            ));
        }
        if found.len() >= MAX_JUMPS {
            bail!(crate::lang::tr_args(
                "Too many jump hosts in a row: the limit is {}",
                &[&MAX_JUMPS]
            ));
        }
        seen.push(next.clone());
        found.push(next.clone());
        current = next;
    }
    found.reverse();
    Ok(found)
}

// -- Opening the stream -----------------------------------------------------

async fn open_proxy(
    proxy: &Proxy,
    default_port: u16,
    limit: Duration,
    name: &str,
) -> Result<TcpStream> {
    let host = proxy.host.trim();
    if host.is_empty() {
        bail!("The {name} proxy has no address");
    }
    let port = if proxy.port == 0 {
        default_port
    } else {
        proxy.port
    };
    let opening = TcpStream::connect((host, port));
    match tokio::time::timeout(limit, opening).await {
        Err(_) => bail!("The {name} proxy did not answer"),
        Ok(Err(error)) => bail!("Could not reach the {name} proxy: {error}"),
        Ok(Ok(stream)) => Ok(stream),
    }
}

/// The stream to `host:port`, directly or through the connection's proxy.
///
/// `Jump` is not handled here: a jump needs a whole session first, and
/// `connect_routed` builds that.
pub async fn open_stream(
    host: &str,
    port: u16,
    options: &ConnectionOptions,
    report: Report<'_>,
) -> Result<BoxedWire> {
    let limit = super::options::reach_limit(options);
    let proxy = &options.proxy;
    let (name, default_port) = match proxy.kind {
        ProxyKind::Direct => {
            let stream = super::session::reach(host, port, limit, report).await?;
            if options.tcp_nodelay {
                let _ = stream.set_nodelay(true);
            }
            return Ok(Box::new(stream));
        }
        ProxyKind::Http => ("HTTP", 8080),
        ProxyKind::Socks5 => ("SOCKS5", 1080),
        ProxyKind::Jump => bail!(
            "This connection goes through a jump host and must be opened from the connection list"
        ),
    };
    report(
        Stage::Reach,
        crate::lang::tr_args("Reaching the {} proxy", &[&name]),
    );
    let mut stream = open_proxy(proxy, default_port, limit, name).await?;
    if options.tcp_nodelay {
        let _ = stream.set_nodelay(true);
    }
    report(
        Stage::Reach,
        crate::lang::tr_args("Asking the proxy for {}", &[&authority(host, port)]),
    );
    let handshake = async {
        match proxy.kind {
            ProxyKind::Http => http_connect(&mut stream, host, port, proxy).await,
            _ => socks5_connect(&mut stream, host, port, proxy).await,
        }
    };
    tokio::time::timeout(HANDSHAKE_LIMIT, handshake)
        .await
        .map_err(|_| anyhow!("The {name} proxy did not answer the request"))??;
    report(Stage::Reach, crate::lang::tr("The proxy opened the way"));
    Ok(Box::new(stream))
}

impl SshSession {
    /// Opens the connection through `jumps` (first to connect first), then
    /// through the destination's own proxy when there are none.
    ///
    /// Every jump host is a real session: it authenticates with the credential
    /// of its own saved connection and is checked against `hosts` like any
    /// server. An unknown one comes back as `HostNotTrusted` naming THAT host,
    /// so the window asks about the jump host's fingerprint, not the target's.
    pub async fn connect_routed(
        target: Target<'_>,
        credential: Credential,
        hosts: &[TrustedHost],
        options: &ConnectionOptions,
        settings: SessionSettings,
        jumps: Vec<Hop>,
        report: Report<'_>,
    ) -> std::result::Result<Self, ConnectError> {
        let mut via: Option<Arc<SshSession>> = None;
        for hop in jumps {
            let label = hop.label.clone();
            report(
                Stage::Reach,
                crate::lang::tr_args("Reaching the jump host {}", &[&label]),
            );
            let stream = match &via {
                None => open_stream(&hop.host, hop.port, &hop.options, report).await?,
                Some(previous) => previous.open_tunnel(&hop.host, hop.port).await?,
            };
            let inside = |stage, text: String| {
                report(stage, crate::lang::tr_args("Jump host: {}", &[&text]))
            };
            let hop_target = Target {
                host: &hop.host,
                port: hop.port,
                username: &hop.username,
            };
            let link = Link {
                stream,
                via: via.take(),
            };
            let session = Self::connect_on(
                link,
                hop_target,
                hop.credential,
                hosts,
                &hop.options,
                SessionSettings::default(),
                &inside,
            )
            .await
            .map_err(|error| match error {
                ConnectError::Failed(cause) => ConnectError::Failed(anyhow!(
                    "{}",
                    crate::lang::tr_args("Jump host {}: {}", &[&label, &cause])
                )),
                other => other,
            })?;
            via = Some(Arc::new(session));
        }
        let stream = match &via {
            None => open_stream(target.host, target.port, options, report).await?,
            Some(previous) => {
                report(
                    Stage::Reach,
                    crate::lang::tr_args(
                        "Opening {} through the jump host",
                        &[&authority(target.host, target.port)],
                    ),
                );
                previous.open_tunnel(target.host, target.port).await?
            }
        };
        Self::connect_on(
            Link { stream, via },
            target,
            credential,
            hosts,
            options,
            settings,
            report,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Result<Option<String>> + 'a {
        move |id| {
            Ok(pairs
                .iter()
                .find(|(from, _)| *from == id)
                .map(|(_, to)| to.to_string()))
        }
    }

    #[test]
    fn a_connection_with_no_jump_has_an_empty_chain() {
        assert!(chain("a", links(&[])).unwrap().is_empty());
    }

    #[test]
    fn the_chain_starts_at_the_outermost_jump_host() {
        let found = chain("a", links(&[("a", "b"), ("b", "c")])).unwrap();
        assert_eq!(found, ["c", "b"]);
    }

    #[test]
    fn a_chain_that_closes_on_itself_is_refused() {
        let error = chain("a", links(&[("a", "b"), ("b", "a")])).unwrap_err();
        assert!(error.to_string().contains("loop"));
        let alone = chain("a", links(&[("a", "a")])).unwrap_err();
        assert!(alone.to_string().contains("loop"));
        // A loop that does not include the start is caught the same way.
        assert!(chain("a", links(&[("a", "b"), ("b", "c"), ("c", "b")])).is_err());
    }

    #[test]
    fn a_chain_longer_than_the_limit_is_refused() {
        let names: Vec<String> = (0..10).map(|n| format!("n{n}")).collect();
        let pairs: Vec<(&str, &str)> = names
            .windows(2)
            .map(|pair| (pair[0].as_str(), pair[1].as_str()))
            .collect();
        let error = chain("n0", links(&pairs)).unwrap_err();
        assert!(error.to_string().contains("Too many"));
    }
}
