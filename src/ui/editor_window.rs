//! The editor's own window: where the editor opens by default.
//!
//! Not a `BlockWindow`: that one is keyed by session id, ends the session when it
//! closes and is fed by property for one session, and the editor is not the view
//! of a session. This window hosts the same `EditorView` a block does. It reads
//! its own instance of `EditorStore` (Slint globals are not shared between
//! windows) and `editor_host.rs` writes the document into that instance.
//!
//! There is one, and it exists exactly while the editor is shown in a window.

use std::sync::Arc;

use slint::ComponentHandle;

use super::editor_host::{replace_window, window};
use super::{theme_flow, AppWindow, EditorStore, EditorWindow, Theme};
use crate::backend::Backend;

/// Opens the window, or brings the one that exists to the front.
pub(super) fn open(main: &AppWindow, backend: &Arc<Backend>) {
    if show() {
        return;
    }
    let Ok(window) = EditorWindow::new() else {
        return;
    };

    // A new window is born with the default theme: Slint globals do not cross windows.
    apply_theme(&window);
    super::editor_chrome::bind(&window);
    super::editor_flow::bind_store(
        &window.global::<EditorStore>(),
        main.as_weak(),
        Arc::clone(backend),
    );

    let (handle, facade) = (main.as_weak(), Arc::clone(backend));
    window.on_close_requested(move || {
        if let Some(main) = handle.upgrade() {
            super::editor_flow::window_close_requested(&main, &facade);
        }
    });

    let (handle, facade) = (main.as_weak(), Arc::clone(backend));
    window.on_reattach_requested(move || {
        if let Some(main) = handle.upgrade() {
            super::editor_flow::relocate(&main, &facade, true);
        }
    });

    // Alt+F4 and the taskbar close through the system, without passing through our
    // button. The window stays: whether it goes depends on the question about
    // unsaved edits, and the handler above is what closes it.
    let handle = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.invoke_close_requested();
        }
        slint::CloseRequestResponse::KeepWindowShown
    });

    let _ = window.show();
    replace_window(Some(window));
}

/// Brings the window to the front. False when there is none.
pub(super) fn show() -> bool {
    match window() {
        Some(window) => {
            let _ = window.show();
            true
        }
        None => false,
    }
}

/// Closes the window, if there is one. Says nothing about the document.
pub(super) fn drop_window() {
    if let Some(window) = replace_window(None) {
        let _ = window.hide();
    }
}

fn apply_theme(window: &EditorWindow) {
    window
        .global::<Theme>()
        .set_preference(theme_flow::current().as_str().into());
}

/// The theme changed: the window has its own `Theme`, and the picture was made
/// with the old colours.
pub(super) fn theme_changed(main: &AppWindow) {
    if let Some(window) = window() {
        apply_theme(&window);
    }
    super::editor_draw::draw(main);
}
