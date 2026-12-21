//! Building a terminal surface, off the interface thread.
//!
//! A `Surface` reads every font on the machine when it is built -- about
//! 30 ms, and again per session on every zoom step. CLAUDE.md forbids that
//! inside a Slint callback, so the work goes to a worker and the result comes
//! back through the event loop.
//!
//! Split from `terminal_surface_flow` only to keep that file under the
//! 500-line limit; it is the same flow and shares its `STATE`.

use std::time::Instant;

use super::terminal_surface_flow::{refit, resized, with_entry, Entry, SETTLE, STATE};
use crate::backend::Backend;
use crate::libs::terminal_render::Surface;

/// it. Building reads every font on the machine, about 30 ms, so it runs on a
/// worker and the entry appears when it is done (`install`).
pub(super) fn ensure(session: &str, scale: f32) {
    let spawn = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.entries.contains_key(session) || state.building.contains(session) {
            return None;
        }
        state.building.insert(session.to_owned());
        Some((state.family.clone(), state.size * scale))
    });
    let Some((family, px)) = spawn else {
        return;
    };
    let session = session.to_owned();
    std::thread::spawn(move || {
        let surface = Surface::new(&family, px);
        let _ = slint::invoke_from_event_loop(move || {
            install(session, surface, (family, px), scale);
        });
    });
}

/// The first surface of a session is ready: gives it its entry, and replays
/// the size the widget reported in the meantime.
fn install(session: String, surface: Surface, font: (String, f32), scale: f32) {
    let waiting = STATE.with(|state| {
        let mut state = state.borrow_mut();
        // `forget` takes the session out of `building`: the block is gone.
        if !state.building.remove(&session) {
            return None;
        }
        let entry = Entry {
            surface,
            font,
            widget: (0, 0),
            scale,
            skin: super::terminal_theme::Skin::of(
                true,
                slint::Color::from_rgb_u8(13, 14, 17),
                slint::Color::from_rgb_u8(231, 233, 239),
            ),
            grid: (0, 0),
            dirty: true,
            needs_full: true,
            typed: false,
            repaint_at: None,
            scroll: 0.0,
            last: None,
            rebuilding: false,
        };
        state.entries.insert(session.clone(), entry);
        Some(state.waiting.remove(&session))
    });
    if let Some(Some((w, h, scale, skin))) = waiting {
        resized(&session, w, h, scale, skin);
    }
}

/// A surface for another face or size is ready: swaps it in and fits again,
/// which builds one more if the preference moved on meanwhile.
fn install_font(session: &str, surface: Surface, font: (String, f32)) {
    let swapped = with_entry(session, |entry| {
        entry.surface = surface;
        entry.font = font;
        entry.rebuilding = false;
        entry.dirty = true;
        entry.needs_full = true;
    });
    if swapped.is_some() {
        refit(session);
    }
}

/// Gives the surface its font and works out the grid from the widget.
///
/// A font change is built on a worker: until it arrives the old surface keeps
/// painting and the grid is left alone, so a zoom step never stalls the frame.
pub(super) fn fit(entry: &mut Entry, session: &str, family: &str, size: f32, backend: &Backend) {
    let px = size * entry.scale;
    if entry.font.0 != family || entry.font.1 != px {
        if !entry.rebuilding {
            entry.rebuilding = true;
            let (session, family) = (session.to_owned(), family.to_owned());
            std::thread::spawn(move || {
                let surface = Surface::new(&family, px);
                let _ = slint::invoke_from_event_loop(move || {
                    install_font(&session, surface, (family, px));
                });
            });
        }
        return;
    }
    let cell = entry.surface.metrics();
    if entry.widget.0 == 0 || entry.widget.1 == 0 {
        return;
    }
    let grid = (
        (entry.widget.0 / cell.cell_w.max(1)).max(1),
        (entry.widget.1 / cell.cell_h.max(1)).max(1),
    );
    entry.dirty = true;
    if grid != entry.grid {
        entry.grid = grid;
        backend.session_resize(session, grid.0, grid.1);
        entry.repaint_at = Some(Instant::now() + SETTLE);
    }
}
