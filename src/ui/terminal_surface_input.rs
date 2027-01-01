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
pub(super) fn pointer(
    backend: &Backend,
    session: &str,
    action: &str,
    x: f32,
    y: f32,
    button: i32,
    mods: i32,
) {
    // Counted ONCE. It used to be counted again for our own scrollback after
    // the program had been asked, and the second count added the movement
    // twice: a wheel hid it, because a notch is whole lines, but the few
    // pixels a finger or a touchpad sends at a time came out at random.
    let lines = match action {
        "scroll" => scroll_lines(session, y),
        _ => 0,
    };

    // The program running in the terminal gets first refusal. `htop`, `vim`,
    // `tmux` and `mc` ask for the mouse; while one of them holds it, a click
    // belongs to it and not to our selection. Shift takes it back, which the
    // router decides, not us.
    if offer_to_program(backend, session, action, (x, y), lines, button, mods) {
        return;
    }

    let (a, b) = match action {
        // A position: the surface says which cell it is.
        "press" | "drag" | "move" | "hover" | "link" => {
            let Some((col, row)) = with_entry(session, |entry| entry.surface.hit(x, y)) else {
                return;
            };
            (col as i32, row as i32)
        }
        "scroll" if lines == 0 => return,
        "scroll" => (lines, 0),
        // Release, paste, zoom, hover-clear and the search bar have no position.
        _ => (0, 0),
    };

    super::terminal_pointer_flow::handle(backend, session, action, a, b);

    // A selection that follows the mouse and a search hit are painted now,
    // not on the next frame.
    paint_now(session);
}

/// Hands the gesture to the program, and says whether it took it.
///
/// A wheel notch is offered as a wheel, because a program that asked for the
/// mouse wants the notch, and one on the alternate screen that did not wants
/// arrow keys. Both come back as bytes to write; neither is our scrollback.
fn offer_to_program(
    backend: &Backend,
    session: &str,
    action: &str,
    (x, y): (f32, f32),
    lines: i32,
    button: i32,
    mods: i32,
) -> bool {
    use crate::backend::MouseGesture;

    if action == "hover-clear" {
        backend.terminal_mouse_left(session);
        return false;
    }
    let (kind, notches) = match action {
        "press" | "release" | "move" => (action, 1),
        "drag" => ("move", 1),
        // One notch per whole line of wheel movement; the remainder is kept
        // by `scroll_lines` for the next event either way.
        "scroll" if lines == 0 => return false,
        "scroll" if lines > 0 => ("wheel-up", lines),
        "scroll" => ("wheel-down", -lines),
        _ => return false,
    };
    let Some((col, row)) = cell_at(session, action, x, y) else {
        return false;
    };
    let mut taken = false;
    for _ in 0..notches {
        taken |= backend.terminal_mouse(
            session,
            kind,
            MouseGesture {
                button,
                mods,
                col,
                row,
            },
        );
    }
    taken
}

/// The cell a gesture happened on. A wheel event reports the pointer column
/// in `x` and the delta in `y`, so its row comes from the pointer, not `y`.
fn cell_at(session: &str, action: &str, x: f32, y: f32) -> Option<(usize, usize)> {
    if action == "scroll" {
        return with_entry(session, |entry| entry.surface.hit(x, 0.0));
    }
    with_entry(session, |entry| entry.surface.hit(x, y))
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
