//! Writing the open file back to the server.

use std::sync::Arc;

use slint::ComponentHandle;

use super::editor_flow::{proceed, with_editor, CLOSE_AFTER_SAVE, OPEN, REQUESTS, SAVING};
use super::editor_host::{self, with_host, Ask};
use super::AppWindow;
use crate::backend::Backend;
use crate::lang;
use crate::libs::editor::Ticket;

/// Writes the file back, off the interface thread.
pub(super) fn save(window: &AppWindow, backend: &Arc<Backend>, then_close: bool) {
    if SAVING.with(|flag| flag.get()) {
        return;
    }
    let Some(ticket) = REQUESTS.with(|requests| requests.borrow().current().cloned()) else {
        return;
    };
    let Some((text, state)) = with_editor(|editor| editor.snapshot()) else {
        return;
    };

    SAVING.with(|flag| flag.set(true));
    CLOSE_AFTER_SAVE.with(|flag| flag.set(then_close));
    editor_host::update(window, |view| view.message = lang::tr("Saving..."));

    let backend = Arc::clone(backend);
    let handle = window.as_weak();
    std::thread::spawn(move || {
        let outcome = backend.sftp_write_text(&ticket.session, &ticket.path, &text);
        let _ = handle.upgrade_in_event_loop(move |window| {
            SAVING.with(|flag| flag.set(false));
            finish_save(
                &window,
                &backend,
                &ticket,
                state,
                outcome.map_err(|error| error.to_string()),
            );
        });
    });
}

fn finish_save(
    window: &AppWindow,
    backend: &Arc<Backend>,
    ticket: &Ticket,
    state: u64,
    outcome: Result<(), String>,
) {
    // Another file took the editor over meanwhile: this result is about a document
    // that is no longer on screen.
    if !REQUESTS.with(|requests| requests.borrow().accepts(ticket)) {
        return;
    }
    let close = CLOSE_AFTER_SAVE.with(|flag| flag.replace(false));

    match outcome {
        Ok(()) => {
            let dirty = OPEN.with(|slot| {
                let mut slot = slot.borrow_mut();
                let editor = slot.as_mut()?;
                editor.mark_saved(state);
                Some(editor.dirty())
            });
            let dirty = dirty.unwrap_or(false);
            with_host(window, |store, _| store.set_dirty(dirty));
            editor_host::update(window, |view| view.message = lang::tr("Saved."));
            if close && !dirty {
                let ask = editor_host::take_ask(window);
                proceed(window, backend, ask);
            } else {
                editor_host::set_ask(window, Ask::None);
            }
        }
        // The write truncates first, so a failure halfway can leave the remote file
        // cut short. The edits stay here, marked as modified.
        Err(error) => {
            editor_host::set_ask(window, Ask::None);
            let note = lang::tr_args(
                "Could not save: {}. The file on the server may be incomplete; your edits are still here.",
                &[&error],
            );
            editor_host::update(window, |view| view.message = note);
        }
    }
}
