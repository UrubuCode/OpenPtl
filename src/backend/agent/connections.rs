//! The AI's SSH connections. They are its own: it neither sees nor uses the
//! user's terminals.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::libs::cancel::CancelToken;
use crate::libs::models::{AgentMode, ConnectionProfile};
use crate::libs::ssh::SshSession;

pub(super) const MAX_CONNECTIONS: usize = 4;

/// What interrupts a wait: the AI giving up, the access being cut or the vault
/// being locked. What does not apply sits in a signal that never fires.
#[derive(Default)]
pub(super) struct Stop {
    pub call: CancelToken,
    pub access: CancelToken,
    pub vault: CancelToken,
}

impl Stop {
    pub(super) async fn wait(&self) {
        tokio::select! {
            () = self.call.cancelled() => {}
            () = self.access.cancelled() => {}
            () = self.vault.cancelled() => {}
        }
    }

    /// What ENDS the connection, which is not the same as what interrupts a
    /// wait.
    ///
    /// The vault locking is deliberately absent. Locking takes away the
    /// right to ACT, and every request already answers `LOCKED` before it
    /// touches anything -- but the connection itself needs no vault to
    /// stay alive: it is an SSH session already established, and the
    /// credential was spent when it opened. Closing it meant the person
    /// locked their vault for a minute and the AI lost the server, the
    /// block and whatever it was in the middle of.
    ///
    /// `wait` still carries the vault, and must: a command in flight when
    /// the vault closes is an action, and actions stop.
    pub(super) async fn wait_closing(&self) {
        tokio::select! {
            () = self.call.cancelled() => {}
            () = self.access.cancelled() => {}
        }
    }

    pub(super) fn is_set(&self) -> bool {
        [&self.call, &self.access, &self.vault]
            .iter()
            .any(|signal| signal.is_cancelled())
    }
}

pub(super) struct Connection {
    /// As it was when connecting. No credential.
    pub profile: ConnectionProfile,
    pub session: SshSession,
    /// The bridge that opened it; another one does not use it.
    pub client: u64,
    /// The application it belongs to, by its proved key.
    ///
    /// `client` is the bridge PROCESS, which changes every restart;
    /// the grant is written against the key. Without this field a
    /// release taken away in the window could not cut the session it
    /// was taken away from, and the connection stayed open until the
    /// application happened to try something.
    pub key: String,
    /// The mode the user saw when confirming.
    pub mode: AgentMode,
    /// The user answered "allow all".
    pub free: AtomicBool,
    pub cut: CancelToken,
    /// One command at a time.
    pub busy: tokio::sync::Mutex<()>,
    /// Writes in flight, by destination path.
    pub uploads: super::uploads::Uploads,
}

impl Connection {
    pub(super) fn is_free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub(super) struct Connections {
    open: Arc<Mutex<HashMap<String, Arc<Connection>>>>,
    /// Slots requested and not yet opened, so the limit covers both.
    opening: Arc<Mutex<usize>>,
}

/// Slot reserved while connecting.
pub(super) struct Reserved(Arc<Mutex<usize>>);

impl Drop for Reserved {
    fn drop(&mut self) {
        *lock(&self.0) -= 1;
    }
}

impl Connections {
    pub(super) fn reserve(&self) -> Option<Reserved> {
        let mut opening = lock(&self.opening);
        if *opening + lock(&self.open).len() >= MAX_CONNECTIONS {
            return None;
        }
        *opening += 1;
        Some(Reserved(Arc::clone(&self.opening)))
    }

    /// Keeps it and starts watching: any of the signals closes the connection,
    /// without depending on a new request. `closed` runs on close.
    pub(super) fn keep(
        &self,
        id: String,
        connection: Connection,
        until: Stop,
        closed: impl FnOnce() + Send + 'static,
    ) {
        let connection = Arc::new(connection);
        lock(&self.open).insert(id.clone(), Arc::clone(&connection));
        let open = Arc::clone(&self.open);
        tokio::spawn(async move {
            tokio::select! {
                () = until.wait_closing() => {}
                () = connection.cut.cancelled() => {}
                () = dropped(&connection.session) => {}
            }
            connection.cut.cancel();
            lock(&open).remove(&id);
            // Lets the running command send its request to end.
            drop(connection.busy.lock().await);
            closed();
            connection.session.disconnect().await;
        });
    }

    pub(super) fn cut(&self, id: &str) {
        if let Some(connection) = lock(&self.open).get(id) {
            connection.cut.cancel();
        }
    }

    pub(super) fn get(&self, id: &str, client: u64) -> Option<Arc<Connection>> {
        let found = lock(&self.open).get(id).cloned();
        found.filter(|connection| connection.client == client && !connection.cut.is_cancelled())
    }

    /// Cuts the ones that satisfy the condition and returns how many there were.
    pub(super) fn cut_where(&self, chosen: impl Fn(&Connection) -> bool) -> usize {
        let open = lock(&self.open);
        let mut total = 0;
        for connection in open.values().filter(|connection| chosen(connection)) {
            connection.cut.cancel();
            total += 1;
        }
        total
    }

    pub(super) fn names(&self) -> Vec<String> {
        let open = lock(&self.open);
        let alive = open.values().filter(|item| !item.cut.is_cancelled());
        let mut names: Vec<_> = alive.map(|item| item.profile.name.clone()).collect();
        names.sort();
        names
    }
}

/// Waits for the connection to drop on its own: server restarted or network
/// lost.
async fn dropped(session: &SshSession) {
    while !session.is_closed() {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|broken| broken.into_inner())
}
