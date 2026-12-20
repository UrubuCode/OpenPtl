//! Open SSH sessions, indexed by id.
//!
//! Sessions live in Rust, not in the interface: `CLAUDE.md` requires a block
//! to be only a view of a session, so that it can be dragged out and become
//! its own window. Keeping the session here, by id, is what makes that
//! possible without reopening the connection.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use tokio::sync::mpsc;

use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionProfile, SecretString};
use crate::libs::ssh::progress::Progress;
use crate::libs::ssh::UntrustedHost;
use crate::libs::ssh::{Credential, SshSession};
use crate::libs::vault::VaultManager;

use super::Backend;

/// Where the session stands.
///
/// The block opens BEFORE the connection exists, showing `Connecting`.
/// Connecting takes seconds — the log of a server with a closed port showed
/// three — and doing it inside the callback froze the whole interface,
/// against the project's rule that nothing blocking runs in a Slint callback.
pub enum SessionState {
    /// Connected, without a shell: an SFTP-only profile, which just browses
    /// files.
    Browsing(Arc<SshSession>),
    Connecting,
    /// Failed. The text is what the user reads inside the block.
    Failed(String),
    /// Waiting for the user to confirm the host key.
    AwaitingHost(String),
    Open(Box<LiveSession>),
}

/// A session that actually connected.
pub struct LiveSession {
    /// The session itself, to open more channels -- SFTP uses the SAME
    /// connection.
    pub session: std::sync::Arc<SshSession>,
    /// Typed bytes, on their way to the channel.
    pub input: mpsc::UnboundedSender<Vec<u8>>,
    /// Resize request for the remote PTY.
    pub resize: mpsc::UnboundedSender<(u32, u32)>,
}

pub struct OpenSession {
    pub profile_id: String,
    pub label: String,
    pub connected_at: String,
    pub state: SessionState,
    /// Files only, no terminal.
    pub browse: bool,
    /// Columns and rows of the block. The block states the size before the
    /// remote terminal exists.
    pub size: (u32, u32),
    pub progress: Arc<Mutex<Progress>>,
    /// This session's grid. It stays with the session and not with the block:
    /// CLAUDE.md requires that a block can become its own window, and for
    /// that any window has to be able to draw the same session.
    pub emulator: Arc<Mutex<crate::libs::terminal::Emulator>>,
    /// Mouse reporting state. Per session, not per block: it only holds the
    /// last cell reported, and two views of one session must not each report
    /// a move the other already sent.
    pub mouse: Mutex<crate::libs::terminal_mouse::MouseEncoder>,
}

/// Everything that is open right now.
#[derive(Default)]
pub struct Sessions {
    open: HashMap<String, OpenSession>,
}

impl Sessions {
    pub fn insert(&mut self, id: String, session: OpenSession) {
        self.open.insert(id, session);
    }

    pub fn remove(&mut self, id: &str) -> Option<OpenSession> {
        self.open.remove(id)
    }

    pub fn get(&self, id: &str) -> Option<&OpenSession> {
        self.open.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &OpenSession)> {
        self.open.iter()
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut OpenSession> {
        self.open.get_mut(id)
    }

    pub fn rows(&self) -> Vec<(String, String, String, String)> {
        let mut rows: Vec<_> = self
            .open
            .iter()
            .map(|(id, session)| {
                (
                    id.clone(),
                    session.profile_id.clone(),
                    session.label.clone(),
                    session.connected_at.clone(),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.3.cmp(&b.3));
        rows
    }
}

/// Shared handle to the session map.
pub type SharedSessions = Arc<Mutex<Sessions>>;

/// Whoever tells the interface that the grid changed.
///
/// A stored `Fn`, and not a channel: the interface has to come back through
/// Slint's event loop, and only it knows how to do that.
/// What the interface registers to be notified.
type RedrawCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default, Clone)]
pub struct Redraw {
    callback: Arc<Mutex<Option<RedrawCallback>>>,
}

impl Redraw {
    pub fn set(&self, callback: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut slot) = self.callback.lock() {
            *slot = Some(Arc::new(callback));
        }
    }

    pub fn notify(&self) {
        let callback = self.callback.lock().ok().and_then(|slot| slot.clone());
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// Connection data of the profile, with the secret read on the spot.
///
/// The secret is fetched by record and returned along with it, to be
/// consumed and discarded: it is not kept anywhere in the facade.
pub(super) fn credential_of(
    vault: &VaultManager,
    profile: &ConnectionProfile,
) -> Result<Credential> {
    if let Some(keychain_id) = profile.keychain_id.as_deref() {
        let entry = vault.keychain_by_id(keychain_id)?;
        if let Some(key) = entry.private_key.clone() {
            return Ok(Credential::PrivateKey {
                key,
                passphrase: entry
                    .passphrase
                    .clone()
                    .map(SecretString::from)
                    .or(entry.password.clone()),
                public: entry.public_key.clone(),
            });
        }
        if let Some(password) = entry.password.clone() {
            return Ok(Credential::Password(password));
        }
        return Err(anyhow!(
            "The chosen credential has neither a password nor a key"
        ));
    }

    if let Some(key) = profile.private_key.clone() {
        return Ok(Credential::PrivateKey {
            key,
            passphrase: profile.password.clone(),
            public: None,
        });
    }
    if let Some(password) = profile.password.clone() {
        return Ok(Credential::Password(password));
    }

    Err(anyhow!("This connection has neither a password nor a key"))
}

impl Backend {
    /// Confirms a host's key and stores it in the vault.
    pub fn trust_host(&self, host: &TrustedHost) -> Result<()> {
        self.vault()?.trust_host(host)
    }

    /// Sends typed bytes to the session.
    pub fn session_send(&self, id: &str, bytes: Vec<u8>) {
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get(id) {
                if let SessionState::Open(live) = &session.state {
                    let _ = live.input.send(bytes);
                }
            }
        }
    }

    /// Tells the remote PTY the new size.
    pub fn session_resize(&self, id: &str, cols: u32, rows: u32) {
        let ours = match self.sessions.lock() {
            Ok(mut sessions) => sessions.get_mut(id).map(|session| {
                session.size = (cols, rows);
                if let SessionState::Open(live) = &session.state {
                    let _ = live.resize.send((cols, rows));
                }
            }),
            Err(_) => return,
        };
        // Not a session of ours: the block of an AI connection fits its own
        // screen the same way.
        if ours.is_none() {
            let clamp = |n: u32| n.min(u16::MAX as u32) as u16;
            self.agent_screen_resize(id, clamp(cols), clamp(rows));
        }
    }

    pub fn session_close(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(id);
        }
        self.journal().info("Session closed".to_string());
    }

    /// Open sessions, for the interface to list.
    pub fn session_rows(&self) -> Vec<(String, String, String, String)> {
        self.sessions
            .lock()
            .map(|sessions| sessions.rows())
            .unwrap_or_default()
    }
}

impl Backend {
    /// Sets who is notified when terminal output arrives.
    pub fn on_terminal_output(&self, callback: impl Fn() + Send + Sync + 'static) {
        self.redraw.set(callback);
    }
}

/// Opens the shell with a remote PTY and starts the byte pump.
///
/// Outside the `impl Backend` because it runs inside the async task, after
/// the `Backend` has already returned the id to the interface.
pub(super) async fn open_shell_for(
    session: SshSession,
    emulator: Arc<Mutex<crate::libs::terminal::Emulator>>,
    redraw: Redraw,
    (cols, rows): (u32, u32),
) -> Result<LiveSession> {
    if let Ok(mut term) = emulator.lock() {
        term.resize(cols as u16, rows as u16);
    }
    let shared = std::sync::Arc::new(session);
    let channel = shared.open_shell(cols, rows).await?;

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<(u32, u32)>();

    tokio::spawn(async move {
        let mut channel = channel;
        loop {
            // A synchronized update withholds output until its end sequence;
            // if the server never sends it, only this timer can release it.
            let sync_deadline = emulator.lock().ok().and_then(|term| term.sync_deadline());
            let wake = tokio::time::Instant::from_std(
                sync_deadline.unwrap_or_else(std::time::Instant::now),
            );
            tokio::select! {
                _ = tokio::time::sleep_until(wake), if sync_deadline.is_some() => {
                    let flushed = emulator
                        .lock()
                        .map(|mut term| term.expire_sync(std::time::Instant::now()))
                        .unwrap_or(false);
                    if flushed {
                        redraw.notify();
                    }
                }
                Some(bytes) = input_rx.recv() => {
                    if channel.data(bytes.as_slice()).await.is_err() {
                        break;
                    }
                }
                Some((cols, rows)) = resize_rx.recv() => {
                    if let Ok(mut term) = emulator.lock() {
                        term.resize(cols as u16, rows as u16);
                    }
                    let _ = channel.window_change(cols, rows, 0, 0).await;
                }
                message = channel.wait() => {
                    match message {
                        Some(russh::ChannelMsg::Data { data })
                        | Some(russh::ChannelMsg::ExtendedData { data, .. }) => {
                            // `stderr` goes to the same grid, as in a real
                            // terminal: the shell already interleaves the two.
                            if let Ok(mut term) = emulator.lock() {
                                term.feed(&data);
                            }
                            redraw.notify();
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                else => break,
            }
        }
    });

    Ok(LiveSession {
        session: shared,
        input: input_tx,
        resize: resize_tx,
    })
}

/// Hosts waiting for confirmation, per session.
///
/// Global because the async task fills it and the interface consumes it on
/// the redraw notice; passing a channel per session would complicate more
/// than it solves, since the list is short and ephemeral.
pub(super) fn pending_challenges() -> &'static Mutex<Vec<(String, UntrustedHost)>> {
    static SLOT: std::sync::OnceLock<Mutex<Vec<(String, UntrustedHost)>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Vec::new()))
}

impl Backend {
    /// Takes from the queue a host that needs confirmation, if any.
    pub fn take_pending_challenge(&self) -> Option<(String, UntrustedHost)> {
        pending_challenges().lock().ok()?.pop()
    }
}
