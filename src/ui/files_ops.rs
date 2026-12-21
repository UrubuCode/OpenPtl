//! Transfers and maintenance in the remote explorer.
//!
//! Separate from `files_flow.rs` because browsing is instant and this is not:
//! the work goes to a thread and comes back through the event loop, which is
//! the house rule — a transfer of a few gigabytes inside the callback would
//! freeze the whole window until it finished.

use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, Weak};

use super::{AppWindow, FileStore, TransferRow};
use crate::backend::Backend;
use crate::lang;

/// What a transfer does, so the row knows what to write.
pub(super) enum Job {
    Download {
        path: String,
    },
    Upload {
        local: PathBuf,
        dir: String,
    },
    /// A drop onto a pane of ANOTHER server: streamed from one to the other.
    Copy {
        from_session: String,
        path: String,
        dir: String,
        replace: bool,
    },
    /// A drop inside one server: a rename, so nothing travels.
    Move {
        path: String,
        dir: String,
        replace: bool,
    },
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    super::files_drag::bind(window, Arc::clone(&backend));
    super::files_out::bind(window, Arc::clone(&backend));

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_download_requested(move |session, path| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(into) = pick_folder() else {
                return;
            };
            start(
                &window,
                Arc::clone(&facade),
                &session,
                Job::Download {
                    path: path.to_string(),
                },
                into,
            );
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_upload_requested(move |session| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(local) = pick_file() else {
                return;
            };
            let dir = super::files_state::path_of(&session);
            start(
                &window,
                Arc::clone(&facade),
                &session,
                Job::Upload { local, dir },
                PathBuf::new(),
            );
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_folder_created(move |session, name| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let dir = super::files_state::path_of(&session);
            match facade.sftp_mkdir(&session, &dir, &name) {
                Ok(_) => super::files_flow::reload(&window, &facade, &session),
                Err(error) => report(&window, &session, format!("{error}")),
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_delete_requested(move |session, path, is_dir| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match facade.sftp_remove(&session, &path, is_dir) {
                Ok(()) => super::files_flow::reload(&window, &facade, &session),
                Err(error) => report(&window, &session, format!("{error}")),
            }
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_transfers_cleared(move |session| {
            if let Some(window) = handle.upgrade() {
                super::files_state::with(&session, |files| files.transfers.clear());
                super::files_state::publish(&window);
            }
        });
}

/// Shows a failure in the block of the session it happened to.
pub(super) fn report(window: &AppWindow, session: &str, message: String) {
    super::files_state::with(session, |files| files.message = message);
    super::files_state::publish(window);
}

/// Puts the row in the queue and sends the work off the event loop.
pub(super) fn start(
    window: &AppWindow,
    backend: Arc<Backend>,
    session: &str,
    job: Job,
    into: PathBuf,
) {
    if session.is_empty() {
        return;
    }
    let session = session.to_owned();

    let id = uuid::Uuid::new_v4().to_string();
    let (name, direction) = match &job {
        Job::Download { path } => (last_segment(path), lang::tr("downloading")),
        Job::Copy { path, .. } => (last_segment(path), lang::tr("copying")),
        Job::Move { path, .. } => (last_segment(path), lang::tr("moving")),
        Job::Upload { local, .. } => (
            local
                .file_name()
                .map(|part| part.to_string_lossy().to_string())
                .unwrap_or_default(),
            lang::tr("uploading"),
        ),
    };

    super::files_state::with(&session, |files| {
        files.transfers.push(TransferRow {
            id: id.clone().into(),
            name: name.clone().into(),
            direction: direction.into(),
            progress: 0,
            detail: lang::tr("in progress").into(),
            failed: false,
            done: false,
        });
    });
    super::files_state::publish(window);

    let handle = window.as_weak();
    std::thread::spawn(move || {
        let outcome = match &job {
            Job::Download { path } => backend
                .sftp_download(&session, path, &into)
                .map(|target| target.display().to_string()),
            Job::Upload { local, dir } => backend.sftp_upload(&session, local, dir),
            Job::Copy {
                from_session,
                path,
                dir,
                replace,
            } => backend.sftp_copy_between(from_session, path, &session, dir, *replace),
            Job::Move { path, dir, replace } => {
                backend.sftp_move_into(&session, path, dir, *replace)
            }
        };
        finish(handle, backend, session, id, outcome);
    });
}

/// Closes the queue row and, after a successful upload, lists the folder again.
fn finish(
    handle: Weak<AppWindow>,
    backend: Arc<Backend>,
    session: String,
    id: String,
    outcome: anyhow::Result<String>,
) {
    let _ = handle.upgrade_in_event_loop(move |window| {
        let (detail, failed) = match outcome {
            Ok(target) => (target, false),
            Err(error) => (format!("{}", error), true),
        };

        super::files_state::with(&session, |files| {
            for row in files
                .transfers
                .iter_mut()
                .filter(|row| row.id == id.as_str())
            {
                row.progress = 100;
                row.detail = detail.clone().into();
                row.failed = failed;
                row.done = true;
            }
        });
        super::files_state::publish(&window);

        if !failed {
            super::files_flow::reload(&window, &backend, &session);
        }
    });
}

pub(super) fn last_segment(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// System dialog. Modal and blocking on purpose: it is the user choosing, and
/// the heavy work only starts after they have chosen.
pub(super) fn pick_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(lang::tr("Upload to the server"))
        .pick_file()
}

pub(super) fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(lang::tr("Save where"))
        .pick_folder()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_line_is_named_after_the_file() {
        assert_eq!(last_segment("/var/log/syslog"), "syslog");
        assert_eq!(last_segment("/home/dani/"), "dani");
        assert_eq!(last_segment("solto.txt"), "solto.txt");
    }
}
