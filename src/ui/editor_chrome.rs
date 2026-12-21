//! The editor window's own frame.
//!
//! The window runs with `no-frame`, so dragging, maximizing, minimizing and
//! closing have to exist here. It is the same work `detach_chrome` does for the
//! detached block window, repeated because `EditorWindow` and `BlockWindow` are
//! distinct types and a Slint callback belongs to its type.

use slint::{ComponentHandle, LogicalPosition};

use super::system_move::{self, Handover};
use super::EditorWindow;

/// Wires up dragging and the three window buttons.
pub fn bind(window: &EditorWindow) {
    // Where the window was when the gesture started.
    //
    // Kept instead of re-read on every movement: `set_position` has no immediate
    // effect, so re-reading right after returned the old value and the offset was
    // applied twice — that was what made the window shake.
    let origin = std::rc::Rc::new(std::cell::Cell::new((0.0_f32, 0.0_f32)));

    let handover = std::rc::Rc::new(Handover::default());

    let reader = window.as_weak();
    let writer = window.as_weak();
    system_move::watch_maximized(
        move || reader.upgrade().map(|w| w.window().is_maximized()),
        move |maximized| {
            if let Some(window) = writer.upgrade() {
                window.set_chrome_maximized(maximized);
            }
        },
    );

    let handle = window.as_weak();
    let slot = std::rc::Rc::clone(&origin);
    let gesture = std::rc::Rc::clone(&handover);
    window.on_drag_started(move || {
        gesture.rearm();
        if let Some(window) = handle.upgrade() {
            let at = window
                .window()
                .position()
                .to_logical(window.window().scale_factor());
            slot.set((at.x, at.y));
        }
    });

    let handle = window.as_weak();
    let slot = std::rc::Rc::clone(&origin);
    window.on_dragged(move |dx, dy| {
        let Some(window) = handle.upgrade() else {
            return;
        };

        // On Windows the system runs the drag, which brings snapping with it.
        if handover.take(window.window()) {
            return;
        }

        // Dragging a maximized window restores it, as the usual system behaviour
        // dictates.
        if window.window().is_maximized() {
            window.window().set_maximized(false);
            window.set_chrome_maximized(false);
            let at = window
                .window()
                .position()
                .to_logical(window.window().scale_factor());
            slot.set((at.x, at.y));
            return;
        }

        let (x, y) = slot.get();
        let next = (x + dx, y + dy);
        window
            .window()
            .set_position(LogicalPosition::new(next.0, next.1));
        slot.set(next);
    });

    let handle = window.as_weak();
    window.on_minimize_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.window().set_minimized(true);
        }
    });

    let handle = window.as_weak();
    window.on_maximize_toggled(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let next = !window.window().is_maximized();
        window.window().set_maximized(next);
        window.set_chrome_maximized(next);
    });
}
