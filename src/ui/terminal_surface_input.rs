//! Pointer input for the new terminal path.
//!
//! The classic path computes a cell in Slint and sends the cell. Here Slint
//! sends PHYSICAL pixels and the cell is `Surface::hit`, the same table the
//! picture was painted with, so what is clicked is what was drawn. From the
//! cell on, everything is the code the classic path already uses
//! (`terminal_pointer_flow::handle`): selection, copy on release, paste,
//! addresses, search and zoom are not reimplemented.

use super::terminal_surface_flow::{paint_now, with_entry};
use crate::backend::Backend;

/// A wheel notch is about three lines; a touchpad sends small deltas that add
/// up, so the scroll keeps what is not yet a whole line.
const LINE_FACTOR: f32 = 1.2;

/// Handles one gesture from a surface. `x` and `y` are in physical pixels,
/// except for `scroll`, where `y` is the wheel delta.
pub(super) fn pointer(backend: &Backend, session: &str, action: &str, x: f32, y: f32) {
    let (a, b) = match action {
        // A position: the surface says which cell it is.
        "press" | "drag" | "hover" | "link" => {
            let Some((col, row)) = with_entry(session, |entry| entry.surface.hit(x, y)) else {
                return;
            };
            (col as i32, row as i32)
        }
        "scroll" => match scroll_lines(session, y) {
            0 => return,
            lines => (lines, 0),
        },
        // Release, paste, zoom, hover-clear and the search bar have no position.
        _ => (0, 0),
    };

    super::terminal_pointer_flow::handle(backend, session, action, a, b);

    // A selection that follows the mouse and a search hit are painted now,
    // not on the next frame.
    paint_now(session);
}

/// Whole lines in the wheel movement so far; the rest stays for the next event.
fn scroll_lines(session: &str, delta: f32) -> i32 {
    with_entry(session, |entry| {
        let line = entry.surface.metrics().cell_h as f32 * LINE_FACTOR;
        entry.scroll += delta;
        let whole = (entry.scroll / line).trunc();
        entry.scroll -= whole * line;
        whole as i32
    })
    .unwrap_or(0)
}
