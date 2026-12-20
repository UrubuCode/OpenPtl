//! Tunnels of the open sessions: turning them on and off, and what became of
//! them.
//!
//! The tunnels themselves live in `libs/ssh/forward.rs`, inside each
//! `SshSession`, so they end with it. This module adds the two things that
//! need the backend: the vault lock, and a per-session view for the interface.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};

use super::sessions::{SessionState, SharedSessions};
use super::Backend;
use crate::libs::models::Forward;
use crate::libs::ssh::forward::TunnelStatus;
use crate::libs::ssh::SshSession;
use crate::libs::vault::VaultManager;

/// How often a locked vault is checked for having been opened again.
const LOCK_POLL: Duration = Duration::from_secs(1);

/// The connected session behind an id, whatever its block shows.
fn connected(sessions: &SharedSessions, id: &str) -> Option<Arc<SshSession>> {
    let sessions = sessions.lock().ok()?;
    match &sessions.get(id)?.state {
        SessionState::Open(live) => Some(Arc::clone(&live.session)),
        SessionState::Browsing(session) => Some(Arc::clone(session)),
        _ => None,
    }
}

impl Backend {
    /// What became of each tunnel of a session: open or not, the problem if
    /// it failed, and how many connections it has served. Empty for a session
    /// that is not connected, or whose tunnels were never started.
    pub fn forward_status(&self, session_id: &str) -> Vec<TunnelStatus> {
        connected(&self.sessions, session_id)
            .map(|session| session.forward_status())
            .unwrap_or_default()
    }

    /// Opens a tunnel in a live session, or closes it when `enabled` is off.
    ///
    /// Runs on the runtime and returns at once. A tunnel that cannot open does
    /// not fail the call: its problem appears in `forward_status`, and the
    /// session stays up. Saving the setting is a separate call, the way the
    /// rest of the editor works.
    pub fn forward_set(&self, session_id: &str, forward: Forward) -> Result<()> {
        let session = connected(&self.sessions, session_id)
            .ok_or_else(|| anyhow!("This session is not connected"))?;
        self.runtime.spawn(async move {
            session.set_forward(&forward).await;
        });
        Ok(())
    }

    /// Closes one tunnel of a live session.
    pub fn forward_stop(&self, session_id: &str, forward_id: &str) {
        if let Some(session) = connected(&self.sessions, session_id) {
            let id = forward_id.to_string();
            self.runtime
                .spawn(async move { session.stop_forward(&id).await });
        }
    }

    /// Closes every tunnel of every session whenever the vault locks.
    ///
    /// The sessions themselves survive a lock, but a tunnel is a door someone
    /// else can walk through, and the person who locked the vault no longer
    /// vouches for it. Hangs off `lock_signal`, the one signal every way of
    /// locking drops, so a new path that locks needs no hook here.
    pub(super) fn watch_lock_for_tunnels(&self) {
        let vault = Arc::clone(&self.vault);
        let sessions = Arc::clone(&self.sessions);
        self.runtime.spawn(async move {
            loop {
                let signal = vault.lock().ok().and_then(|v| signal_of(&v));
                if let Some(signal) = signal {
                    signal.cancelled().await;
                    stop_every_tunnel(&sessions);
                }
                tokio::time::sleep(LOCK_POLL).await;
            }
        });
    }
}

fn signal_of(vault: &VaultManager) -> Option<crate::libs::cancel::CancelToken> {
    vault.lock_signal().ok()
}

fn stop_every_tunnel(sessions: &SharedSessions) {
    let live: Vec<Arc<SshSession>> = match sessions.lock() {
        Ok(sessions) => sessions
            .iter()
            .filter_map(|(_, open)| match &open.state {
                SessionState::Open(live) => Some(Arc::clone(&live.session)),
                SessionState::Browsing(session) => Some(Arc::clone(session)),
                _ => None,
            })
            .collect(),
        Err(_) => return,
    };
    for session in live {
        session.stop_forwards();
    }
}
