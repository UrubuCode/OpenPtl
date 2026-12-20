//! What happens to one connection accepted by a tunnel: opening the far end
//! and moving bytes. The bytes are never inspected, kept or logged.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use russh::client::{Handle, Handler, Msg};
use russh::{Channel, ChannelOpenFailure};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use super::forward::Run;
use super::socks::{self, reply};
use crate::libs::models::Forward;

const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

pub(super) async fn serve_local<H: Handler>(
    stream: TcpStream,
    peer: SocketAddr,
    handle: Arc<Handle<H>>,
    forward: Forward,
    run: Run,
) {
    let opening = handle.channel_open_direct_tcpip(
        forward.target_host.clone(),
        forward.target_port as u32,
        peer.ip().to_string(),
        peer.port() as u32,
    );
    let channel = tokio::select! {
        _ = run.halted() => return,
        opened = opening => match opened {
            Ok(channel) => channel,
            Err(_) => return,
        },
    };
    run.state.served.fetch_add(1, Ordering::SeqCst);
    pump(stream, channel, run).await;
}

pub(super) async fn serve_socks<H: Handler>(
    mut stream: TcpStream,
    peer: SocketAddr,
    handle: Arc<Handle<H>>,
    run: Run,
) {
    let negotiated = tokio::time::timeout(HANDSHAKE_LIMIT, socks::negotiate(&mut stream)).await;
    let Ok(Ok(destination)) = negotiated else {
        return;
    };
    let opening = handle.channel_open_direct_tcpip(
        destination.host(),
        destination.port() as u32,
        peer.ip().to_string(),
        peer.port() as u32,
    );
    let opened = tokio::select! {
        _ = run.halted() => return,
        opened = opening => opened,
    };
    match opened {
        Ok(channel) => {
            if socks::send_reply(&mut stream, reply::SUCCEEDED)
                .await
                .is_err()
            {
                return;
            }
            run.state.served.fetch_add(1, Ordering::SeqCst);
            pump(stream, channel, run).await;
        }
        Err(error) => {
            let code = match error {
                russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
                    reply::CONNECTION_REFUSED
                }
                _ => reply::HOST_UNREACHABLE,
            };
            let _ = socks::send_reply(&mut stream, code).await;
        }
    }
}

/// Moves bytes both ways until one side closes or the tunnel is stopped.
pub(super) async fn pump<S>(mut local: S, channel: Channel<Msg>, run: Run)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut remote = channel.into_stream();
    tokio::select! {
        _ = run.halted() => {}
        _ = tokio::io::copy_bidirectional(&mut local, &mut remote) => {}
    }
}
