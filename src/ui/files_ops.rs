//! Transfers and maintenance in the remote explorer.
//!
//! Separate from `files_flow.rs` because browsing is instant and this is not:
//! the work goes to a thread and comes back through the event loop, which is
//! the house rule — a transfer of a few gigabytes inside the callback would
//! freeze the whole window until it finished.

use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel, Weak};

use super::{AppWindow, FileStore, SessionStore, TransferRow};
use crate::backend::Backend;
use crate::lang;

/// What a transfer does, so the row knows what to write.
enum Job {
    Download { path: String },
    Upload { local: PathBuf, dir: String },
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_download_requested(move |path| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(into) = pick_folder() else {
                return;
            };
            start(
                &window,
                Arc::clone(&facade),
                Job::Download {
                    path: path.to_string(),
                },
                into,
            );
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_upload_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(local) = pick_file() else {
            return;
        };
        let dir = window.global::<FileStore>().get_path().to_string();
        start(
            &window,
            Arc::clone(&facade),
            Job::Upload {
                local,
                dir: dir.clone(),
            },
            PathBuf::new(),
        );
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<FileStore>().on_folder_created(move |name| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<FileStore>();
        let session = window.global::<SessionStore>().get_active().to_string();
        let dir = store.get_path().to_string();
        match facade.sftp_mkdir(&session, &dir, &name) {
            Ok(_) => super::files_flow::reload(&window, &facade),
            Err(error) => store.set_message(format!("{}", error).into()),
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_delete_requested(move |path, is_dir| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<FileStore>();
            let session = window.global::<SessionStore>().get_active().to_string();
            match facade.sftp_remove(&session, &path, is_dir) {
                Ok(()) => super::files_flow::reload(&window, &facade),
                Err(error) => store.set_message(format!("{}", error).into()),
            }
        });

    let handle = window.as_weak();
    window.global::<FileStore>().on_transfers_cleared(move || {
        if let Some(window) = handle.upgrade() {
            window
                .global::<FileStore>()
                .set_transfers(ModelRc::new(VecModel::from(Vec::<TransferRow>::new())));
        }
    });
}

/// Puts the row in the queue and sends the work off the event loop.
fn start(window: &AppWindow, backend: Arc<Backend>, job: Job, into: PathBuf) {
    let session = window.global::<SessionStore>().get_active().to_string();
    if session.is_empty() {
        return;
    }

    let id = uuid::Uuid::new_v4().to_string();
    let (name, direction) = match &job {
        Job::Download { path } => (last_segment(path), lang::tr("downloading")),
        Job::Upload { local, .. } => (
            local
                .file_name()
                .map(|part| part.to_string_lossy().to_string())
                .unwrap_or_default(),
            lang::tr("uploading"),
        ),
    };

    push(
        window,
        TransferRow {
            id: id.clone().into(),
            name: name.clone().into(),
            direction: direction.into(),
            progress: 0,
            detail: lang::tr("in progress").into(),
            failed: false,
            done: false,
        },
    );

    let handle = window.as_weak();
    std::thread::spawn(move || {
        let outcome = match &job {
            Job::Download { path } => backend
                .sftp_download(&session, path, &into)
                .map(|target| target.display().to_string()),
            Job::Upload { local, dir } => backend.sftp_upload(&session, local, dir),
        };
        finish(handle, backend, id, outcome);
    });
}

/// Closes the queue row and, after a successful upload, lists the folder again.
fn finish(
    handle: Weak<AppWindow>,
    backend: Arc<Backend>,
    id: String,
    outcome: anyhow::Result<String>,
) {
    let _ = handle.upgrade_in_event_loop(move |window| {
        let (detail, failed) = match outcome {
            Ok(target) => (target, false),
            Err(error) => (format!("{}", error), true),
        };

        let store = window.global::<FileStore>();
        let rows: Vec<TransferRow> = store
            .get_transfers()
            .iter()
            .map(|mut row| {
                if row.id == id.as_str() {
                    row.progress = 100;
                    row.detail = detail.clone().into();
                    row.failed = failed;
                    row.done = true;
                }
                row
            })
            .collect();
        store.set_transfers(ModelRc::new(VecModel::from(rows)));

        if !failed {
            super::files_flow::reload(&window, &backend);
        }
    });
}

/// Appends a row to the queue, keeping the ones already there.
fn push(window: &AppWindow, row: TransferRow) {
    let store = window.global::<FileStore>();
    let mut rows: Vec<TransferRow> = store.get_transfers().iter().collect();
    rows.push(row);
    store.set_transfers(ModelRc::new(VecModel::from(rows)));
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
