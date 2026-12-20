//! Remote SFTP browsing, writing to the `FileStore`.
//!
//! Listing happens over the open session — a new channel on the same
//! connection, never a new handshake. Without a session there is nothing to
//! list, and the page says so instead of staying empty with no explanation.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, FileRow, FileStore, SessionStore};
use crate::backend::Backend;
use crate::lang;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_path_requested(move |path| {
        if let Some(window) = handle.upgrade() {
            load(&window, &facade, &path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_parent_requested(move || {
        if let Some(window) = handle.upgrade() {
            let current = window.global::<FileStore>().get_path().to_string();
            let parent = Backend::sftp_parent(&current);
            load(&window, &facade, &parent);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_reload_requested(move || {
        if let Some(window) = handle.upgrade() {
            let current = window.global::<FileStore>().get_path().to_string();
            load(&window, &facade, &current);
        }
    });
}

/// A listing ready for the screen: the canonical path and the rows.
pub(super) struct Listing {
    pub path: String,
    pub rows: Vec<FileRow>,
}

/// Reads a remote directory and builds the rows.
///
/// Shared between the panel and the detached window. Each one keeps the
/// result in its own place — the window's `FileStore` or the other's
/// properties —, but building the list twice would make the two diverge the
/// day a column changes.
pub(super) fn listing(backend: &Backend, session: &str, path: &str) -> anyhow::Result<Listing> {
    // The path shown is the canonical one the server returned, never the one
    // requested: publishing the request would make "." and links show up in
    // the bar.
    let (shown, entries) = backend.sftp_list(session, path)?;

    let mut rows = Vec::with_capacity(entries.len() + 1);

    // The ".." is a row of the list, not just the bar's button: going up is
    // the most frequent gesture of the explorer, and it is where everybody
    // looks for it.
    if shown != "/" {
        rows.push(FileRow {
            kind: "folder".into(),
            name: "..".into(),
            path: "..".into(),
            is_dir: true,
            size: SharedString::new(),
            modified_at: SharedString::new(),
            mode: SharedString::new(),
            mode_bits: 0,
        });
    }
    rows.extend(entries.into_iter().map(|entry| FileRow {
        // A folder is a folder, even when it is called `logs.json`: the
        // extension does not decide what the entry's type already tells.
        kind: if entry.is_dir {
            "folder".into()
        } else {
            crate::libs::file_kind::classify(&entry.name).into()
        },
        name: entry.name.into(),
        path: entry.path.into(),
        is_dir: entry.is_dir,
        size: if entry.is_dir {
            SharedString::new()
        } else {
            human_size(entry.size).into()
        },
        mode: mode_text(entry.mode, entry.is_dir).into(),
        mode_bits: entry.mode as i32,
        modified_at: entry.modified_at.into(),
    }));

    Ok(Listing { path: shown, rows })
}

/// Lists the open folder again.
///
/// After creating, deleting or uploading: without this the screen keeps
/// showing the directory as it was before the operation, and the user repeats
/// the command thinking it failed.
pub(super) fn reload(window: &AppWindow, backend: &Backend) {
    let current = window.global::<FileStore>().get_path().to_string();
    load(window, backend, &current);
}

/// Reads a remote directory and publishes the rows.
fn load(window: &AppWindow, backend: &Backend, path: &str) {
    let store = window.global::<FileStore>();
    let session = window.global::<SessionStore>().get_active().to_string();

    if session.is_empty() {
        store.set_message(lang::tr("Open a connection to browse files.").into());
        store.set_rows(ModelRc::new(VecModel::from(Vec::<FileRow>::new())));
        return;
    }

    match listing(backend, &session, path) {
        Ok(found) => {
            store.set_path(found.path.into());
            store.set_rows(ModelRc::new(VecModel::from(found.rows)));
            store.set_message(SharedString::new());
        }
        Err(error) => {
            store.set_message(format!("{}", error).into());
        }
    }
}

/// Permissions in the `rwxr-xr-x` format, the way every SFTP client shows them.
///
/// Text and not a number because it is what reads without translation. The
/// octal still exists for the edit dialog, which is where it is useful.
pub(super) fn mode_text(mode: u32, is_dir: bool) -> String {
    let mut out = String::with_capacity(10);
    out.push(if is_dir { 'd' } else { '-' });

    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        out.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        out.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }

    out
}
/// Readable size. Base 1024, the way every SFTP client shows it.
pub(super) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;

    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}

thread_local! {
    /// The session whose root has already been listed.
    ///
    /// This used to be inferred from "the path or the message are not empty",
    /// and the inference froze the screen: ANY message — including a passing
    /// one, like "the connection is still opening" — counted as "already
    /// listed", and the explorer never tried again. It stayed stuck on a text
    /// that had stopped being true seconds later.
    static LISTED: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Lists the root as soon as the browsing session is ready.
///
/// Called on every redraw notice. Without this the files block opened empty
/// and waited for a click on "Reload" that the user had no reason to give:
/// nothing on the screen said a step was missing.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    // The session changed: what is on screen belongs to the previous one.
    // Clearing here is what stops one server's listing from surviving the
    // switch to another.
    if LISTED.with(|listed| *listed.borrow() != session) {
        LISTED.with(|listed| listed.borrow_mut().clear());
        store.set_path("".into());
        store.set_message("".into());
        store.set_rows(ModelRc::new(VecModel::from(Vec::<FileRow>::new())));
    }

    // `is_browsing` alone is not enough: it answers for the intent, and it is
    // true from before the handshake. Asking for the listing then returned
    // "the connection is still opening", and the attempt had already been
    // spent.
    if session.is_empty()
        || !backend.session_is_browsing(&session)
        || !backend.session_is_live(&session)
    {
        return;
    }

    // Already listed: listing again on every frame would flood the server
    // with requests.
    if LISTED.with(|listed| *listed.borrow() == session) {
        return;
    }

    LISTED.with(|listed| *listed.borrow_mut() = session);
    load(window, backend, ".");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `rwxr-xr-x` format is what reads without translation; the octal is
    /// left to the dialog, which is where it is useful.
    #[test]
    fn permissions_read_the_way_every_client_shows_them() {
        assert_eq!(mode_text(0o755, true), "drwxr-xr-x");
        assert_eq!(mode_text(0o644, false), "-rw-r--r--");
        assert_eq!(mode_text(0o600, false), "-rw-------");
        assert_eq!(mode_text(0o777, false), "-rwxrwxrwx");
        assert_eq!(mode_text(0o000, false), "----------");
    }
    #[test]
    fn sizes_read_in_binary_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1024 * 1024 * 3), "3.0 MiB");
    }

    /// The parent of the root is the root: going up past it must not produce an
    /// empty path.
    #[test]
    fn the_parent_of_root_is_root() {
        assert_eq!(Backend::sftp_parent("/"), "/");
        assert_eq!(Backend::sftp_parent("/home"), "/");
        assert_eq!(Backend::sftp_parent("/home/dani/docs"), "/home/dani");
        assert_eq!(Backend::sftp_parent("/home/dani/"), "/home");
    }
}
