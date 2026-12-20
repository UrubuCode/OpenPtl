//! Open a remote file in an editor installed on the machine.
//!
//! Separate from `editor_flow.rs`, which is the built-in editor: here the file
//! leaves the product, and what comes back is a notice that it changed.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, FileStore, SelectOption, SessionStore};
use crate::backend::Backend;
use crate::lang;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    publish(window, &backend);

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_open_with_requested(move |path, editor_id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            open_with(&window, &facade, &path, &editor_id);
        });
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

pub(super) fn open_with(window: &AppWindow, backend: &Arc<Backend>, path: &str, editor_id: &str) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    let Some(editor) = backend
        .external_editors()
        .into_iter()
        .find(|editor| editor.id == editor_id)
    else {
        store.set_message(lang::tr("That editor is no longer installed.").into());
        return;
    };

    match backend.edit_externally(&session, path, &editor) {
        Ok(reports) => {
            store.set_message(
                lang::tr_args(
                    "Opened in {}. Saving there sends it back to the server.",
                    &[&editor.label],
                )
                .into(),
            );

            // The watcher speaks through a channel; bringing its speech to the event loop is
            // what allows saying "sent back" without the user having to ask.
            let handle = window.as_weak();
            std::thread::spawn(move || {
                while let Ok(message) = reports.recv() {
                    let handle = handle.clone();
                    let _ = handle.upgrade_in_event_loop(move |window| {
                        window.global::<FileStore>().set_message(message.into());
                    });
                }
            });
        }
        Err(error) => store.set_message(format!("{error}").into()),
    }
}
