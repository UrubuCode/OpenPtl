//! Remote SFTP browsing, writing to the `FileStore`.
//!
//! Listing happens over the open session — a new channel on the same
//! connection, never a new handshake. Without a session there is nothing to
//! list, and the page says so instead of staying empty with no explanation.

use std::sync::Arc;

use slint::{ComponentHandle, SharedString};

use super::{AppWindow, FileRow, FileStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_path_requested(move |session, path| {
            if let Some(window) = handle.upgrade() {
                load(&window, &facade, &session, &path);
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_parent_requested(move |session| {
            if let Some(window) = handle.upgrade() {
                let parent = Backend::sftp_parent(&super::files_state::path_of(&session));
                load(&window, &facade, &session, &parent);
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_reload_requested(move |session| {
            if let Some(window) = handle.upgrade() {
                reload(&window, &facade, &session);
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

/// Lists the folder a session has open, again.
///
/// After creating, deleting or uploading: without this the screen keeps
/// showing the directory as it was before the operation, and the user repeats
/// the command thinking it failed.
pub(super) fn reload(window: &AppWindow, backend: &Backend, session: &str) {
    let current = super::files_state::path_of(session);
    load(window, backend, session, &current);
}

/// Lists a session's folder again without holding the interface.
///
/// Used after a transfer: the listing is read in a thread, and only if the
/// pane is still in the folder it was asked for does it replace the rows (the
/// person may have gone elsewhere while the transfer ran). A held file is not
/// disturbed: the result waits for the gesture to end.
pub(super) fn reload_async(window: &AppWindow, backend: std::sync::Arc<Backend>, session: &str) {
    if session.is_empty() {
        return;
    }
    let wanted = super::files_state::path_of(session);
    let (handle, session) = (window.as_weak(), session.to_owned());
    std::thread::spawn(move || {
        let outcome = listing(&backend, &session, &wanted);
        let _ = handle.upgrade_in_event_loop(move |window| {
            if super::files_state::path_of(&session) != wanted {
                return;
            }
            super::files_state::with(&session, |files| match outcome {
                Ok(found) => {
                    files.path = found.path;
                    files.rows = found.rows;
                    files.message.clear();
                }
                Err(error) => files.message = format!("{error}"),
            });
            super::files_state::publish_soft(&window);
        });
    });
}

/// Reads a remote directory and publishes the rows of THAT session.
fn load(window: &AppWindow, backend: &Backend, session: &str, path: &str) {
    if session.is_empty() {
        return;
    }

    let outcome = listing(backend, session, path);
    super::files_state::with(session, |files| match outcome {
        Ok(found) => {
            files.path = found.path;
            files.rows = found.rows;
            files.message.clear();
        }
        Err(error) => files.message = format!("{error}"),
    });
    super::files_state::publish(window);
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

/// Lists the root of every files block whose session is ready.
///
/// Called on every redraw notice. Without this the files block opened empty
/// and waited for a click on "Reload" that the user had no reason to give:
/// nothing on the screen said a step was missing.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    for session in files_sessions() {
        // Only a live session can be listed: asking before the handshake
        // returned "the connection is still opening", and the attempt had
        // already been spent. The intent flag (`session_is_browsing`) is not
        // asked: a combined block's session has a shell and is not "browse
        // only", and `files_sessions` holds only blocks that show files.
        if !backend.session_is_live(&session) {
            continue;
        }

        // Already listed: listing again on every frame would flood the server
        // with requests.
        let first = super::files_state::with(&session, |files| {
            let first = !files.listed;
            files.listed = true;
            first
        });
        if first {
            load(window, backend, &session, ".");
        }
    }
}

/// The sessions that have a files block in the workspace, each once.
fn files_sessions() -> Vec<String> {
    super::workspace_flow::with_workspaces(|state| {
        let mut sessions: Vec<String> = Vec::new();
        for block in state.tabs.iter().flat_map(|tab| &tab.blocks) {
            if matches!(
                block.kind,
                super::BlockKind::Files | super::BlockKind::Combined
            ) && !block.session.is_empty()
                && !sessions.contains(&block.session)
            {
                sessions.push(block.session.clone());
            }
        }
        sessions
    })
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
