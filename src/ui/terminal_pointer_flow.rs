//! Mouse gestures on the terminal: select, copy, paste and scrollback.
//!
//! The grid and its selection live in Rust, keyed by session, so the workspace
//! block and the detached window share this one path. Slint sends cells; what a
//! press means (character, word or line) is decided here from the click count.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::backend::Backend;
use crate::libs::terminal_pointer::Pointer;

/// Presses closer together than this, on the same cell, count as one gesture.
const MULTI_CLICK: Duration = Duration::from_millis(400);

#[derive(Clone, Copy)]
struct LastPress {
    at: Instant,
    cell: (i32, i32),
    clicks: u8,
}

thread_local! {
    /// Only the event loop thread receives pointer events.
    static LAST: Cell<Option<LastPress>> = const { Cell::new(None) };
}

/// Handles one gesture. Never blocks: every call is a short lock on the grid.
pub fn handle(backend: &Backend, session: &str, action: &str, a: i32, b: i32) {
    // Search, addresses and zoom: they publish to the interface, which a
    // pointer event on the grid does not.
    if super::terminal_view_flow::handle(backend, session, action, a, b) {
        return;
    }

    let event = match action {
        "press" => Pointer::Press {
            col: a,
            row: b,
            clicks: count_clicks((a, b)),
        },
        "drag" => Pointer::Drag { col: a, row: b },
        "release" => Pointer::Release,
        "scroll" => Pointer::Scroll(a),
        "paste" => {
            super::session_flow::paste(backend, session);
            return;
        }
        _ => return,
    };

    if let Some(text) = backend.terminal_pointer(session, event) {
        // Copy on release is the convention of terminals of this kind.
        super::clipboard::copy(&text);
    }
}

/// 1, 2 or 3 for consecutive presses on the same cell, then back to 1.
fn count_clicks(cell: (i32, i32)) -> u8 {
    let now = Instant::now();
    let clicks = LAST.with(|last| match last.get() {
        Some(previous) if previous.cell == cell && now - previous.at < MULTI_CLICK => {
            previous.clicks % 3 + 1
        }
        _ => 1,
    });
    LAST.with(|last| {
        last.set(Some(LastPress {
            at: now,
            cell,
            clicks,
        }))
    });
    clicks
}
