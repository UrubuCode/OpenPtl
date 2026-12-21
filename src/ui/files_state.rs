//! What each files block shows, keyed by session.
//!
//! The panel used to keep ONE path and ONE list for the whole window, so two
//! SFTP blocks drew the same folder and browsing in one moved the other. The
//! state is now a map from session id to its own folder, rows, message and
//! transfer queue, and `publish` hands Slint one `FileListing` per session —
//! the same shape `SessionStore.terminal-frames` has for the terminal.
//!
//! Rust is the source of truth; the detached window keeps its own copy in its
//! own properties and does not go through here.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, FileDragStore, FileListing, FileRow, FileStore, TransferRow};

/// One session's explorer.
#[derive(Default, Clone)]
pub(super) struct SessionFiles {
    pub path: String,
    pub message: String,
    pub rows: Vec<FileRow>,
    pub transfers: Vec<TransferRow>,
    /// The root was already requested. Without it the redraw notice, which
    /// fires on every chunk of output, would list again on every frame.
    pub listed: bool,
}

/// The map itself, apart from the thread-local so tests can own one.
#[derive(Default)]
pub(super) struct Registry {
    sessions: HashMap<String, SessionFiles>,
}

impl Registry {
    /// The session's state, created empty the first time it is asked for.
    pub fn entry(&mut self, session: &str) -> &mut SessionFiles {
        self.sessions.entry(session.to_owned()).or_default()
    }

    pub fn path(&self, session: &str) -> String {
        self.sessions
            .get(session)
            .map(|files| files.path.clone())
            .unwrap_or_default()
    }

    pub fn forget(&mut self, session: &str) {
        self.sessions.remove(session);
    }

    /// Ordered by session id so the model does not reshuffle between publishes.
    fn listings(&self) -> Vec<FileListing> {
        let mut ids: Vec<&String> = self.sessions.keys().collect();
        ids.sort();
        ids.into_iter()
            .map(|id| {
                let files = &self.sessions[id];
                FileListing {
                    session: id.as_str().into(),
                    path: files.path.as_str().into(),
                    message: files.message.as_str().into(),
                    rows: ModelRc::new(VecModel::from(files.rows.clone())),
                    transfers: ModelRc::new(VecModel::from(files.transfers.clone())),
                }
            })
            .collect()
    }
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
    /// A republish was asked for while the person held a file, and waits for them to let go.
    static DEFERRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs something on one session's state.
pub(super) fn with<R>(session: &str, action: impl FnOnce(&mut SessionFiles) -> R) -> R {
    REGISTRY.with(|registry| action(registry.borrow_mut().entry(session)))
}

/// The folder a session is showing, empty before the first listing.
pub(super) fn path_of(session: &str) -> String {
    REGISTRY.with(|registry| registry.borrow().path(session))
}

/// Drops a closed session's state and tells the interface.
pub(super) fn forget(window: &AppWindow, session: &str) {
    REGISTRY.with(|registry| registry.borrow_mut().forget(session));
    publish(window);
}

/// Hands every session's listing to the store.
pub(super) fn publish(window: &AppWindow) {
    let listings = REGISTRY.with(|registry| registry.borrow().listings());
    window
        .global::<FileStore>()
        .set_listings(ModelRc::new(VecModel::from(listings)));
    super::files_drag::cancel_if_active(window);
}

/// Republishes without disturbing a file the person is holding.
///
/// Rebuilding the rows destroys the one under the pointer, so `publish` ends
/// the gesture. A refresh that arrives from the network (a transfer finishing,
/// a listing coming back) is not a reason to take the file out of someone's
/// hand: it waits, and `flush_deferred` shows it when the gesture ends.
pub(super) fn publish_soft(window: &AppWindow) {
    if window.global::<FileDragStore>().get_active() {
        DEFERRED.with(|flag| flag.set(true));
    } else {
        DEFERRED.with(|flag| flag.set(false));
        publish(window);
    }
}

/// Shows what `publish_soft` held back.
pub(super) fn flush_deferred(window: &AppWindow) {
    if DEFERRED.with(|flag| flag.replace(false)) {
        publish(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> FileRow {
        FileRow {
            name: name.into(),
            ..FileRow::default()
        }
    }

    /// The defect this module exists for: two sessions, two folders.
    #[test]
    fn two_sessions_keep_their_own_folder() {
        let mut registry = Registry::default();
        registry.entry("a").path = "/var/log".into();
        registry.entry("b").path = "/home/dani".into();

        assert_eq!(registry.path("a"), "/var/log");
        assert_eq!(registry.path("b"), "/home/dani");

        // Browsing in one leaves the other where it was.
        registry.entry("a").path = "/etc".into();
        assert_eq!(registry.path("b"), "/home/dani");
    }

    #[test]
    fn rows_and_messages_do_not_leak_between_sessions() {
        let mut registry = Registry::default();
        registry.entry("a").rows = vec![row("syslog")];
        registry.entry("a").message = "denied".into();
        registry.entry("b");

        let listings = registry.listings();
        assert_eq!(listings.len(), 2);
        let by = |id: &str| listings.iter().find(|item| item.session == id).unwrap();
        assert_eq!(slint::Model::row_count(&by("a").rows), 1);
        assert_eq!(slint::Model::row_count(&by("b").rows), 0);
        assert_eq!(by("a").message, "denied");
        assert_eq!(by("b").message, "");
    }

    #[test]
    fn an_unknown_session_has_no_path_and_forgetting_it_is_harmless() {
        let mut registry = Registry::default();
        assert_eq!(registry.path("ghost"), "");
        registry.forget("ghost");
        registry.entry("a").path = "/".into();
        registry.forget("a");
        assert!(registry.listings().is_empty());
    }

    #[test]
    fn the_queue_belongs_to_its_session() {
        let mut registry = Registry::default();
        registry.entry("a").transfers.push(TransferRow::default());
        assert_eq!(registry.entry("a").transfers.len(), 1);
        assert!(registry.entry("b").transfers.is_empty());
    }
}
