//! Blocks detached into their own windows.
//!
//! Slint imposes two things that shape this file:
//!
//! **Globals are not shared between windows.** Each window has its own instance,
//! so the detached window does not read the `AppWindow`'s `SessionStore`. It
//! receives everything by property, and Rust is the one that fills them in.
//!
//! **Slint does not reparent a live component.** Detaching is not moving the
//! block: it is destroying it on the canvas and creating an equivalent one in the
//! new window. That only loses nothing because the session lives in Rust — the
//! grid belongs to the session, not to the block, exactly to support this.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use slint::ComponentHandle;

use super::{AppWindow, BlockKind, BlockWindow, HostChallenge, SessionStore};
use crate::backend::Backend;

thread_local! {
    /// Open windows, by session id.
    ///
    /// `thread_local` and not a global: a Slint window only exists on the event loop
    /// thread, and trying to keep it anywhere else would lie about where it can be
    /// touched.
    static DETACHED: RefCell<HashMap<String, BlockWindow>> = RefCell::new(HashMap::new());
}

/// Takes a block off the canvas and opens its window.
pub fn detach(
    main: &AppWindow,
    backend: Arc<Backend>,
    session_id: &str,
    label: &str,
    kind: BlockKind,
) {
    // Already detached: brings the existing window to the front instead of opening
    // another one for the same session.
    let already = DETACHED.with(|open| {
        open.borrow()
            .get(session_id)
            .map(|window| {
                let _ = window.show();
                true
            })
            .unwrap_or(false)
    });
    if already {
        return;
    }

    let Ok(window) = BlockWindow::new() else {
        return;
    };

    // A new window is born with the default theme: Slint globals do not cross windows.
    super::theme_flow::apply_to_block(&window);
    super::terminal_view_flow::apply_to_block(&window);

    window.set_session(session_id.into());
    window.set_label(label.into());
    window.set_kind(kind);

    // Physical pixels in; the cell is found in Rust.
    let id = session_id.to_string();
    window.on_surface_resized(move |width, height, scale, dark, bg, fg| {
        let skin = super::terminal_theme::Skin::of(dark, bg, fg);
        super::terminal_surface_flow::resized(&id, width, height, scale, skin);
    });

    // Wired for an AI connection's window too. Read-only is a property of
    // the other END, not of this wiring: that screen is not a session, so it
    // has no input channel and nothing typed or pasted reaches anything.
    // Leaving the callbacks unwired only took away selecting and copying,
    // which are local and were the one thing worth having here.
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_input_sent(move |text, ctrl, alt, shift| {
        super::session_flow::send_key(&facade, &id, &text, ctrl, alt, shift);
    });
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_surface_pointer(move |action, x, y, button, mods| {
        super::terminal_surface_input::pointer(&facade, &id, &action, x, y, button, mods);
    });
    super::terminal_surface_flow::seed(&window, session_id);

    let main_handle = main.as_weak();
    let facade_for_reattach = Arc::clone(&backend);
    let id = session_id.to_string();
    let label_owned = label.to_string();
    window.on_reattach_requested(move || {
        close(&id);
        if let Some(main) = main_handle.upgrade() {
            let kind = if matches!(kind, BlockKind::Agent) {
                kind
            } else if facade_for_reattach.session_is_browsing(&id) {
                BlockKind::Files
            } else {
                BlockKind::Terminal
            };
            let connection = facade_for_reattach.session_profile(&id).unwrap_or_default();
            let name = super::workspace_flow::connection_name(&facade_for_reattach, &connection);
            super::workspace_flow::open_session_block(
                &main,
                &id,
                &label_owned,
                &connection,
                &name,
                kind,
            );
        }
    });

    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_retry_requested(move || facade.session_retry(&id));

    // Answering in the detached window calls the SAME handler as the main one: the
    // pending key is a single one, and two paths to accept it would give two ways
    // of recording the same host in the vault.
    let answering = main.as_weak();
    window.on_challenge_accepted(move || {
        if let Some(main) = answering.upgrade() {
            main.global::<SessionStore>().invoke_challenge_accepted();
        }
    });

    let answering = main.as_weak();
    window.on_challenge_rejected(move || {
        if let Some(main) = answering.upgrade() {
            main.global::<SessionStore>().invoke_challenge_rejected();
        }
    });
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_log_copied(move || super::connect_flow::copy_log(&facade, &id));

    super::detach_chrome::bind(&window);
    super::detach_files::bind(&window, main, Arc::clone(&backend), session_id);
    // Closing the window ends the session unless another view of it is still on
    // screen (an editor block shares its files block's session): `retire` counts.
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    let closing = main.as_weak();
    window.on_close_requested(move || {
        close(&id);
        if let Some(main) = closing.upgrade() {
            super::session_release::retire(&main, &facade, &[(id.clone(), kind)]);
        }
    });

    // Alt+F4 and the taskbar close through the system, without passing through our
    // button: without this the window vanished and the session carried on, out of sight.
    let handle = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.invoke_close_requested();
        }
        slint::CloseRequestResponse::HideWindow
    });
    // Lists the root on opening, if the session is already ready: the files window
    // was born empty, because the panel's `FileStore` does not cross over to here.
    // If it is still connecting, the one who lists is the redraw notice, as soon as
    // it becomes ready.
    if matches!(kind, BlockKind::Files) && backend.session_is_live(session_id) {
        window.set_listed(true);
        super::detach_files::list(&window, &backend, session_id, ".");
    }

    let _ = window.show();
    DETACHED.with(|open| {
        open.borrow_mut().insert(session_id.to_string(), window);
    });

    refresh(main, &backend);
}

pub fn is_open(session_id: &str) -> bool {
    DETACHED.with(|open| open.borrow().contains_key(session_id))
}

/// Closes a session's window, if there is one.
pub fn close(session_id: &str) {
    DETACHED.with(|open| {
        if let Some(window) = open.borrow_mut().remove(session_id) {
            let _ = window.hide();
        }
    });
}

/// Pushes the connection state to every detached window.
///
/// Called on the same redraw notice as the main window: the session is a single
/// one, and the ones that draw it are all the windows that show it.
pub fn refresh(main: &AppWindow, backend: &Backend) {
    if DETACHED.with(|open| open.borrow().is_empty()) {
        return;
    }
    let connecting = backend.connecting();
    DETACHED.with(|open| {
        for (session_id, window) in open.borrow().iter() {
            let view = connecting.iter().find(|view| view.session == *session_id);
            window.set_connecting(view.is_some());
            if let Some(view) = view {
                window.set_progress(super::connect_flow::to_progress(view));
            }

            // The key question follows the window: whoever detached while the connection was
            // coming up would be left with nowhere to answer it.
            let challenge = main.global::<SessionStore>().get_challenge();
            window.set_challenge(if challenge.id == session_id.as_str() {
                challenge
            } else {
                HostChallenge::default()
            });

            if matches!(window.get_kind(), BlockKind::Files) {
                // Nothing listed yet and the session is already ready: the opening attempt
                // caught the connection halfway, and without this second one the window would
                // stay stuck on the notice forever.
                if !window.get_listed() && backend.session_is_live(session_id) {
                    window.set_listed(true);
                    super::detach_files::list(window, backend, session_id, ".");
                }

                // Besides that, a files window has no grid: writing the state on top would
                // erase the listing on every redraw notice.
                continue;
            }

            // The surface paints the grid itself, on its own frame: all that is
            // pushed here is the status line.
            let status = backend.session_status(session_id);
            window.set_status(status.unwrap_or_default().into());
        }
    });
}

/// Runs something on every detached window, for state Rust pushes to all of
/// them (the terminal font and overlay), since a global does not cross windows.
pub fn for_each(mut action: impl FnMut(&str, &BlockWindow)) {
    DETACHED.with(|open| {
        for (session_id, window) in open.borrow().iter() {
            action(session_id, window);
        }
    });
}
