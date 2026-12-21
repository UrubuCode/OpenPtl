//! Open a remote file in an editor installed on the machine.
//!
//! Separate from `editor_flow.rs`, which is the built-in editor: here the file
//! leaves the product, and what comes back is a notice that it changed.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, FileStore, SelectOption};
use crate::backend::Backend;
use crate::lang;

/// Deletes the downloaded copies of remote files when dropped.
///
/// Held by `bridge::run` for as long as the window lives, so the copies go when it
/// closes. A crash skips it; the next start sweeps what is left.
pub struct CopiesGuard;

impl Drop for CopiesGuard {
    fn drop(&mut self) {
        crate::backend::finish_external_edits();
    }
}

#[must_use]
pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> CopiesGuard {
    crate::backend::sweep_external_edits();
    publish(window, &backend);

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_open_with_requested(move |session, path, editor_id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            open_with(&window, &facade, &session, &path, &editor_id);
        });
    CopiesGuard
}

/// Publishes the editors found.
///
/// Once, on opening: searching the `PATH` every time the menu opens would cost a
/// disk scan per click, and nobody installs an editor with the application open
/// expecting it to show up at that very instant.
fn publish(window: &AppWindow, backend: &Backend) {
    let options: Vec<SelectOption> = backend
        .external_editors()
        .into_iter()
        .map(|editor| SelectOption {
            id: editor.id.into(),
            label: editor.label.into(),
        })
        .collect();

    window
        .global::<FileStore>()
        .set_editors(ModelRc::new(VecModel::from(options)));
}

pub(super) fn open_with(
    window: &AppWindow,
    backend: &Arc<Backend>,
    session: &str,
    path: &str,
    editor_id: &str,
) {
    let Some(editor) = backend
        .external_editors()
        .into_iter()
        .find(|editor| editor.id == editor_id)
    else {
        super::files_ops::report(
            window,
            session,
            lang::tr("That editor is no longer installed."),
        );
        return;
    };

    // Downloading the file is a network read: it runs off the interface thread, and
    // the answer comes back through the event loop.
    let handle = window.as_weak();
    let backend = Arc::clone(backend);
    let session = session.to_owned();
    let path = path.to_owned();
    std::thread::spawn(move || {
        let say = |text: String| {
            let handle = handle.clone();
            let session = session.clone();
            let _ = handle.upgrade_in_event_loop(move |window| {
                super::files_ops::report(&window, &session, text);
            });
        };

        match backend.edit_externally(&session, &path, &editor) {
            Ok(reports) => {
                say(lang::tr_args(
                    "Opened in {}. Saving there sends it back to the server.",
                    &[&editor.label],
                ));
                // The watcher speaks through a channel; bringing its speech to the event
                // loop is what allows saying "sent back" without being asked.
                while let Ok(message) = reports.recv() {
                    say(message);
                }
            }
            Err(error) => say(format!("{error}")),
        }
    });
}
