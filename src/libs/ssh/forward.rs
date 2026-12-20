//! Tunnels over an open session: local (`-L`), remote (`-R`) and dynamic (`-D`).
//!
//! A tunnel belongs to its session. `Tunnels` lives inside `SshSession`, and
//! dropping the session cancels a token that every listener and every pumping
//! task selects on, so a closed session cannot leave a port held. The vault
//! lock reaches the same place through `stop_all`.
//!
//! Nothing here records what travels through a tunnel: bytes are counted at
//! most, never kept, and nothing in this module logs.
//!
//! The default listening address is the loopback one (`Forward::bind_address`).
//! Nothing in this file widens it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{Handle, Handler, Msg};
use russh::Channel;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

use super::tunnel_serve::{pump, serve_local, serve_socks};
use crate::libs::cancel::{CancelOnDrop, CancelToken};
use crate::libs::models::{Forward, ForwardKind};

/// Connections served at once by one tunnel; the next waits at the OS backlog.
const MAX_CONCURRENT: usize = 256;
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const CLEANUP_LIMIT: Duration = Duration::from_secs(3);
/// How often a tunnel notices that its connection died on its own.
const LIVENESS_PERIOD: Duration = Duration::from_secs(2);

/// What the interface may ask about one tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelStatus {
    pub id: String,
    /// Listening (or, for a remote tunnel, accepted by the server).
    pub open: bool,
    /// Why it is not open, in words for the person. `None` while fine.
    pub problem: Option<String>,
    /// Connections served since it opened.
    pub served: u64,
}

#[derive(Default)]
pub(super) struct ForwardState {
    pub(super) open: AtomicBool,
    pub(super) served: AtomicU64,
    problem: Mutex<Option<String>>,
}

impl ForwardState {
    fn fail(&self, text: String) {
        self.open.store(false, Ordering::SeqCst);
        if let Ok(mut slot) = self.problem.lock() {
            *slot = Some(text);
        }
    }

    fn snapshot(&self, id: &str) -> TunnelStatus {
        TunnelStatus {
            id: id.to_string(),
            open: self.open.load(Ordering::SeqCst),
            problem: self.problem.lock().ok().and_then(|slot| slot.clone()),
            served: self.served.load(Ordering::SeqCst),
        }
    }
}

/// Stops a tunnel's work: its own token, or the whole session's.
#[derive(Clone)]
pub(super) struct Run {
    stop: CancelToken,
    session: CancelToken,
    pub(super) state: Arc<ForwardState>,
}

impl Run {
    pub(super) async fn halted(&self) {
        tokio::select! {
            _ = self.stop.cancelled() => {}
            _ = self.session.cancelled() => {}
        }
    }
}

struct Running {
    stop: CancelToken,
    pub(super) state: Arc<ForwardState>,
    task: JoinHandle<()>,
}

/// Where a connection the server opens for a remote tunnel goes.
#[derive(Clone)]
pub struct Route {
    host: String,
    port: u16,
    run: Run,
}

/// What the client handler needs to answer the server.
#[derive(Default)]
pub struct Routes {
    by_port: Mutex<HashMap<u32, Route>>,
}

impl Routes {
    /// The destination for a connection the server opened on `port`, if WE
    /// asked for that port. The server can open anything; only what was
    /// requested is accepted.
    pub fn route_for(&self, port: u32) -> Option<Route> {
        self.by_port.lock().ok()?.get(&port).cloned()
    }

    fn add(&self, port: u32, route: Route) {
        if let Ok(mut table) = self.by_port.lock() {
            table.insert(port, route);
        }
    }

    /// Removes the entry only if it is still the one `state` registered, so a
    /// tunnel being replaced cannot erase its successor's route.
    fn remove(&self, port: u32, state: &Arc<ForwardState>) {
        if let Ok(mut table) = self.by_port.lock() {
            if table
                .get(&port)
                .is_some_and(|held| Arc::ptr_eq(&held.run.state, state))
            {
                table.remove(&port);
            }
        }
    }
}

impl Route {
    /// Connects out to the local target and pumps. Runs on its own task: the
    /// handler callback is awaited by the session loop and must not wait on a
    /// connect.
    pub fn deliver(self, channel: Channel<Msg>) {
        tokio::spawn(async move {
            let address = (self.host.as_str(), self.port);
            let connecting = tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect(address));
            let Ok(Ok(stream)) = connecting.await else {
                return;
            };
            self.run.state.served.fetch_add(1, Ordering::SeqCst);
            pump(stream, channel, self.run).await;
        });
    }
}

/// The tunnels of one session.
pub struct Tunnels {
    session: CancelToken,
    routes: Arc<Routes>,
    running: Mutex<HashMap<String, Running>>,
    /// Dropping the session drops this, which cancels `session`.
    _guard: CancelOnDrop,
}

impl Default for Tunnels {
    fn default() -> Self {
        Self::new()
    }
}

impl Tunnels {
    pub fn new() -> Self {
        let session = CancelToken::new();
        Self {
            routes: Arc::new(Routes::default()),
            running: Mutex::new(HashMap::new()),
            _guard: CancelOnDrop::new(session.clone()),
            session,
        }
    }

    /// For the client handler, which answers the server's channel opens.
    pub fn routes(&self) -> Arc<Routes> {
        Arc::clone(&self.routes)
    }

    /// Opens `forward` if it is enabled, replacing any tunnel of the same id.
    ///
    /// An incomplete or failed tunnel is not an error of the caller: it is
    /// recorded as that tunnel's problem and the session carries on.
    pub async fn start<H>(&self, handle: Arc<Handle<H>>, forward: &Forward)
    where
        H: Handler + 'static,
    {
        self.stop(&forward.id).await;
        if !forward.enabled || self.session.is_cancelled() {
            return;
        }
        let state = Arc::new(ForwardState::default());
        let stop = CancelToken::new();
        let task = if !forward.is_complete() {
            state.fail("The tunnel is missing a port or a destination".into());
            tokio::spawn(async {})
        } else {
            let run = Run {
                stop: stop.clone(),
                session: self.session.clone(),
                state: Arc::clone(&state),
            };
            let forward = forward.clone();
            match forward.kind {
                ForwardKind::Remote => {
                    let routes = Arc::clone(&self.routes);
                    tokio::spawn(run_remote(handle, forward, run, routes))
                }
                _ => tokio::spawn(run_listener(handle, forward, run)),
            }
        };
        let running = Running { stop, state, task };
        if let Ok(mut table) = self.running.lock() {
            table.insert(forward.id.clone(), running);
        }
    }

    /// Turns one tunnel off and waits until its port is free again.
    pub async fn stop(&self, id: &str) {
        let taken = self
            .running
            .lock()
            .ok()
            .and_then(|mut table| table.remove(id));
        if let Some(running) = taken {
            running.stop.cancel();
            let _ = tokio::time::timeout(CLEANUP_LIMIT * 2, running.task).await;
        }
    }

    /// Stops everything without waiting: the vault lock cannot be made to
    /// wait on a network round trip. Each task releases its own port.
    pub fn stop_all(&self) {
        if let Ok(running) = self.running.lock() {
            for held in running.values() {
                held.stop.cancel();
            }
        }
    }

    /// One row per tunnel that was started, whatever became of it.
    pub fn status(&self) -> Vec<TunnelStatus> {
        let Ok(running) = self.running.lock() else {
            return Vec::new();
        };
        let mut rows: Vec<_> = running
            .iter()
            .map(|(id, held)| held.state.snapshot(id))
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }
}

/// Words for a bind failure, naming the port.
fn bind_problem(error: &std::io::Error, address: &str, port: u16) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::AddrInUse => format!("Port {port} on {address} is already in use"),
        ErrorKind::PermissionDenied => {
            format!("No permission to listen on port {port} of {address}")
        }
        ErrorKind::AddrNotAvailable => format!("The address {address} is not available here"),
        _ => format!("Could not listen on {address}:{port}: {error}"),
    }
}

/// Resolves when the connection ends on its own, which nobody tells us.
async fn connection_lost<H: Handler>(handle: &Handle<H>) {
    let mut tick = tokio::time::interval(LIVENESS_PERIOD);
    loop {
        tick.tick().await;
        if handle.is_closed() {
            return;
        }
    }
}

/// `-L` and `-D`: a local listener, one task per accepted connection.
async fn run_listener<H: Handler + 'static>(handle: Arc<Handle<H>>, forward: Forward, run: Run) {
    let address = forward.bind_address().to_string();
    let port = forward.bind_port;
    let listener = match TcpListener::bind((address.as_str(), port)).await {
        Ok(listener) => listener,
        Err(error) => {
            run.state.fail(bind_problem(&error, &address, port));
            return;
        }
    };
    run.state.open.store(true, Ordering::SeqCst);

    let room = Arc::new(Semaphore::new(MAX_CONCURRENT));
    loop {
        let accepted = tokio::select! {
            _ = run.halted() => break,
            _ = connection_lost(&handle) => break,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, peer)) = accepted else {
            // A transient accept failure (too many files) must not spin.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let Ok(permit) = Arc::clone(&room).try_acquire_owned() else {
            continue;
        };
        let (handle, run, forward) = (Arc::clone(&handle), run.clone(), forward.clone());
        tokio::spawn(async move {
            let _permit = permit;
            match forward.kind {
                ForwardKind::Dynamic => serve_socks(stream, peer, handle, run).await,
                _ => serve_local(stream, peer, handle, forward, run).await,
            }
        });
    }
    // Dropping the listener here is what frees the port.
    run.state.open.store(false, Ordering::SeqCst);
}

/// `-R`: asks the server to listen, then waits to be told of connections.
async fn run_remote<H: Handler + 'static>(
    handle: Arc<Handle<H>>,
    forward: Forward,
    run: Run,
    routes: Arc<Routes>,
) {
    let address = forward.bind_address().to_string();
    let port = forward.bind_port as u32;
    // Registered before the request: the server may open a channel the
    // instant it accepts.
    routes.add(
        port,
        Route {
            host: forward.target_host.clone(),
            port: forward.target_port,
            run: run.clone(),
        },
    );
    let asking = handle.tcpip_forward(address.clone(), port);
    let asked = tokio::select! {
        _ = run.halted() => {
            routes.remove(port, &run.state);
            return;
        }
        asked = asking => asked,
    };
    if asked.is_err() {
        routes.remove(port, &run.state);
        run.state.fail(format!(
            "The server refused to listen on port {port} of {address}"
        ));
        return;
    }
    run.state.open.store(true, Ordering::SeqCst);

    tokio::select! {
        _ = run.halted() => {}
        _ = connection_lost(&handle) => {}
    }
    run.state.open.store(false, Ordering::SeqCst);
    routes.remove(port, &run.state);
    // Best effort: a dead connection cannot answer, and the server forgets
    // the listener with it.
    let _ = tokio::time::timeout(CLEANUP_LIMIT, handle.cancel_tcpip_forward(address, port)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_nobody_widened_listens_on_the_loopback() {
        let forward = Forward {
            kind: ForwardKind::Dynamic,
            bind_port: 1080,
            ..Forward::default()
        };
        assert_eq!(forward.bind_address(), "127.0.0.1");
    }

    #[test]
    fn an_incomplete_tunnel_is_refused_before_anything_opens() {
        let forward = Forward {
            kind: ForwardKind::Local,
            bind_port: 8080,
            ..Forward::default()
        };
        assert!(!forward.is_complete());
    }

    #[test]
    fn a_port_in_use_names_the_port() {
        let error = std::io::Error::from(std::io::ErrorKind::AddrInUse);
        let text = bind_problem(&error, "127.0.0.1", 8080);
        assert!(text.contains("8080") && text.contains("in use"), "{text}");
    }

    #[test]
    fn a_new_tunnel_set_has_nothing_to_report() {
        assert!(Tunnels::new().status().is_empty());
    }

    #[test]
    fn dropping_the_tunnels_stops_what_hangs_off_them() {
        let tunnels = Tunnels::new();
        let session = tunnels.session.clone();
        assert!(!session.is_cancelled());
        drop(tunnels);
        assert!(session.is_cancelled());
    }

    #[test]
    fn only_a_requested_port_has_a_route() {
        let routes = Routes::default();
        assert!(routes.route_for(9000).is_none());
        let state = Arc::new(ForwardState::default());
        let route = Route {
            host: "127.0.0.1".into(),
            port: 80,
            run: Run {
                stop: CancelToken::new(),
                session: CancelToken::new(),
                state: Arc::clone(&state),
            },
        };
        routes.add(9000, route);
        assert!(routes.route_for(9000).is_some());
        // A different tunnel's state cannot remove it.
        routes.remove(9000, &Arc::new(ForwardState::default()));
        assert!(routes.route_for(9000).is_some());
        routes.remove(9000, &state);
        assert!(routes.route_for(9000).is_none());
    }
}
