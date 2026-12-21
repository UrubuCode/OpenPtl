//! Dragging a remote file out of the window, to Explorer or any other target.
//!
//! Slint offers no operating-system drag, so on Windows this makes the call
//! itself (`os_drag`). The sequence, when the held item crosses the window
//! edge (`FileDragStore.left-window`):
//!
//! 1. the file is staged on this computer, off the event loop, up to a size
//!    cap (`backend::sftp_stage`); meanwhile the chip says it is preparing;
//! 2. if the person still holds the button, is still outside, and still holds
//!    the same item, our own gesture is put away (`FileDragStore.cancel`) and
//!    the system's drag starts;
//! 3. `DoDragDrop` runs its modal loop and returns on drop, release or Escape;
//! 4. the button-up was taken by the system, so Slint is told it happened.
//!
//! Everywhere else the signal is ignored and the drag behaves as before.

use std::sync::Arc;

use slint::ComponentHandle;

use super::{AppWindow, FileDragStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<FileDragStore>()
        .on_left_window(move |session, path, is_dir| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            leave(
                &window,
                Arc::clone(&backend),
                session.as_str(),
                path.as_str(),
                is_dir,
            );
        });
}

#[cfg(not(windows))]
fn leave(_: &AppWindow, _: Arc<Backend>, _: &str, _: &str, _: bool) {}

#[cfg(windows)]
mod native {
    use std::cell::Cell;
    use std::path::PathBuf;

    use super::*;
    use crate::backend::sftp_stage::{discard, StageError};
    use crate::lang;

    thread_local! {
        /// Which left-window signal a finished staging belongs to.
        static TOKEN: Cell<u64> = const { Cell::new(0) };
    }

    fn say(window: &AppWindow, text: String, kind: i32) {
        let store = window.global::<FileDragStore>();
        store.set_verdict(text.into());
        store.set_verdict_kind(kind);
    }

    pub(super) fn leave(
        window: &AppWindow,
        backend: Arc<Backend>,
        session: &str,
        path: &str,
        is_dir: bool,
    ) {
        if path.is_empty() || path == ".." {
            return;
        }
        if is_dir {
            say(
                window,
                lang::tr("Folders cannot be dragged out of the window"),
                3,
            );
            return;
        }
        let token = TOKEN.with(|cell| {
            cell.set(cell.get() + 1);
            cell.get()
        });
        let name = crate::ui::files_ops::last_segment(path);
        say(
            window,
            lang::tr_args("Preparing {} to drag out", &[&name]),
            1,
        );

        let (session, path) = (session.to_string(), path.to_string());
        let handle = window.as_weak();
        std::thread::spawn(move || {
            let staged = backend.sftp_stage(&session, &path);
            let _ = handle.upgrade_in_event_loop(move |window| {
                arrived(&window, token, &session, &path, staged);
            });
        });
    }

    fn arrived(
        window: &AppWindow,
        token: u64,
        session: &str,
        path: &str,
        staged: anyhow::Result<PathBuf>,
    ) {
        let store = window.global::<FileDragStore>();
        let current = TOKEN.with(Cell::get) == token
            && store.get_active()
            && store.get_outside()
            && store.get_source_path().as_str() == path;
        let staged = match staged {
            Ok(file) => file,
            Err(error) => {
                if current {
                    say(window, sentence(&error), 3);
                }
                return;
            }
        };
        // The person let go, came back, or picked something else: the staged
        // copy has no use.
        if !current || !crate::ui::os_drag::left_button_down() {
            discard(&staged);
            return;
        }

        // Our gesture is over BEFORE the modal loop, so nothing can leave it armed.
        crate::ui::files_drag::cancel(window);
        let outcome = crate::ui::os_drag::drag_file(&staged);
        // The system took the button-up; Slint's touch area still thinks it is down.
        release_pointer(window);
        crate::ui::files_drag::cancel(window);
        // Cancelled or failed: nothing took the copy. A completed drop keeps it
        // until exit, because the target may still be reading it.
        if !matches!(outcome, Ok(true)) {
            discard(&staged);
        }
        if let Err(error) = outcome {
            crate::ui::files_ops::report(
                window,
                session,
                lang::tr_args("Could not drag the file out: {}", &[&error]),
            );
        }
    }

    fn release_pointer(window: &AppWindow) {
        window
            .window()
            .dispatch_event(slint::platform::WindowEvent::PointerReleased {
                position: slint::LogicalPosition::new(-1.0e4, -1.0e4),
                button: slint::platform::PointerEventButton::Left,
            });
    }

    fn sentence(error: &anyhow::Error) -> String {
        match error.downcast_ref::<StageError>() {
            Some(StageError::Folder) => lang::tr("Folders cannot be dragged out of the window"),
            Some(StageError::TooLarge) => {
                lang::tr("This file is too large to drag out; use Download")
            }
            None => lang::tr_args("Could not drag the file out: {}", &[&error.to_string()]),
        }
    }
}

#[cfg(windows)]
use native::leave;
