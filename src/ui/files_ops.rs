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
    /// A file or a whole folder from this computer.
    Upload {
        local: PathBuf,
        dir: String,
        replace: bool,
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
    super::os_drop::register(window, Arc::clone(&backend));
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
            super::files_upload::begin(&window, Arc::clone(&facade), &session, dir, vec![local]);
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
                .map(|target| Done::Text(target.display().to_string())),
            Job::Upload {
                local,
                dir,
                replace,
            } => {
                let tick = ticker(handle.clone(), session.clone(), id.clone());
                backend
                    .sftp_upload_tree(&session, local, dir, *replace, tick)
                    .map(Done::Upload)
            }
            Job::Copy {
                from_session,
                path,
                dir,
                replace,
            } => backend
                .sftp_copy_between(from_session, path, &session, dir, *replace)
                .map(Done::Text),
            Job::Move { path, dir, replace } => backend
                .sftp_move_into(&session, path, dir, *replace)
                .map(Done::Text),
        };
        finish(handle, backend, session, id, outcome);
    });
}

/// How a job ended, before the event loop words it.
///
/// The sentence is made on the event loop, not in the worker: the language is
/// chosen there, and a failure that wrote nothing must still say what it was.
pub(super) enum Done {
    Text(String),
    Upload(crate::backend::UploadOutcome),
}

/// A progress callback for the worker: at most twice a second, and only when
/// the percentage moved, because every update republishes the pane.
fn ticker(
    handle: Weak<AppWindow>,
    session: String,
    id: String,
) -> impl Fn(crate::backend::UploadProgress) + Send + Sync + 'static {
    let gate = std::sync::Mutex::new((handle, std::time::Instant::now(), -1i32));
    move |progress| {
        let percent = percent_of(&progress);
        let Ok(mut gate) = gate.lock() else {
            return;
        };
        if gate.2 == percent
            || gate.1.elapsed() < std::time::Duration::from_millis(500)
            || progress.done_files >= progress.total_files
        {
            return;
        }
        gate.1 = std::time::Instant::now();
        gate.2 = percent;
        let (session, id) = (session.clone(), id.clone());
        let _ = gate.0.upgrade_in_event_loop(move |window| {
            super::files_state::with(&session, |files| {
                for row in files
                    .transfers
                    .iter_mut()
                    .filter(|row| row.id == id.as_str() && !row.done)
                {
                    row.progress = percent;
                    if progress.total_files > 1 {
                        row.detail = lang::tr_args(
                            "{} of {} files",
                            &[
                                &progress.done_files.to_string(),
                                &progress.total_files.to_string(),
                            ],
                        )
                        .into();
                    }
                }
            });
            super::files_state::publish_soft(&window);
        });
    }
}

/// Bytes when there are any, files otherwise; never 100 before it is over.
fn percent_of(progress: &crate::backend::UploadProgress) -> i32 {
    let (done, total) = if progress.total_bytes > 0 {
        (progress.done_bytes, progress.total_bytes)
    } else {
        (progress.done_files as u64, progress.total_files as u64)
    };
    if total == 0 {
        return 0;
    }
    ((done.saturating_mul(100) / total) as i32).min(99)
}

/// The sentence for a finished job, and whether it failed.
fn wording(outcome: anyhow::Result<Done>) -> (String, bool) {
    match outcome {
        Err(error) => (format!("{error:#}"), true),
        Ok(Done::Text(target)) => (target, false),
        Ok(Done::Upload(done)) => {
            let mut text = if done.failed > 0 {
                lang::tr_args(
                    "{} failed: {}",
                    &[
                        &done.failed.to_string(),
                        &done.first_error.clone().unwrap_or_default(),
                    ],
                )
            } else {
                done.target.clone()
            };
            if done.links > 0 {
                text.push_str(" · ");
                text.push_str(&lang::tr_args(
                    "{} links skipped",
                    &[&done.links.to_string()],
                ));
            }
            if done.unusable > 0 {
                text.push_str(" · ");
                text.push_str(&lang::tr_args(
                    "{} items skipped",
                    &[&done.unusable.to_string()],
                ));
            }
            (text, done.failed > 0)
        }
    }
}

/// Closes the queue row and lists the folder again.
///
/// On failure too: a half-written tree has put things in the folder, and
/// leaving the pane as it was would hide exactly what went wrong. The listing
/// is aimed at the session the transfer belonged to, not at whichever pane
/// happens to be active, and it is read off the event loop.
fn finish(
    handle: Weak<AppWindow>,
    backend: Arc<Backend>,
    session: String,
    id: String,
    outcome: anyhow::Result<Done>,
) {
    let _ = handle.upgrade_in_event_loop(move |window| {
        let (detail, failed) = wording(outcome);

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
        super::files_state::publish_soft(&window);
        super::files_flow::reload_async(&window, backend, &session);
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
