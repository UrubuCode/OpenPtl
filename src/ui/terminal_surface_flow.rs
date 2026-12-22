//! The terminal on screen: our own rasteriser, one `Surface` per session.
//!
//! Rust keeps a `Surface` per session and gives Slint a single picture to
//! show, and it decides WHEN to draw:
//!
//! - **One frame at most.** Output only marks sessions dirty; one timer on the
//!   interface thread paints each dirty, visible session once per frame.
//! - **Nothing changed, nothing sent.** `Surface::paint` returns `None` when
//!   the screen is the same, and then no `Image` is built and no property set.
//! - **Typing is immediate.** A keystroke arms `typed`; the first output that
//!   follows paints at once instead of waiting for the next tick. xterm.js
//!   keeps one boolean for exactly this, and it is what makes a terminal feel
//!   instant instead of laggy.
//! - **Hidden is free.** A session that is not on screen (another workspace
//!   tab, a minimized block, a hidden window) is skipped, keeps its dirty
//!   flag, and is delivered in full when it comes back.
//!
//! Everything is in PHYSICAL pixels: the widget reports its physical size, the
//! font is sized as `size * scale`, and the grid is `size / cell` with the
//! whole-pixel cell the surface reports, so nothing is rounded twice.
//!
//! Pointer input is in `terminal_surface_input.rs`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
    VecModel, Weak,
};

use super::terminal_surface_build::{ensure, fit};
use super::terminal_theme::{theme_for, Skin};
use super::{AppWindow, BlockKind, BlockWindow, Section, SessionStore, ShellStore, TerminalFrame};
use crate::backend::Backend;
use crate::libs::terminal_render::{Screen, Surface, Underline};

const FRAME: Duration = Duration::from_millis(16);
const BLINK: Duration = Duration::from_millis(500);
/// How long after a resize the screen is painted once more: the emulator
/// takes the new size on the PTY task, a moment after the request.
pub(super) const SETTLE: Duration = Duration::from_millis(120);

/// What one session needs to be drawn.
pub(super) struct Entry {
    pub(super) surface: Surface,
    /// Family and size in physical pixels the surface was last given.
    pub(super) font: (String, f32),
    /// The widget, in physical pixels.
    pub(super) widget: (u32, u32),
    pub(super) scale: f32,
    pub(super) skin: Skin,
    /// Columns and rows last sent to the remote PTY.
    pub(super) grid: (u32, u32),
    pub(super) dirty: bool,
    /// Delivered in full on the next paint, even if nothing changed: the
    /// block was not on screen, or its picture holder is new.
    pub(super) needs_full: bool,
    /// A key was sent; the next output paints without waiting for the tick.
    pub(super) typed: bool,
    pub(super) repaint_at: Option<Instant>,
    /// Wheel movement not yet worth a line, in physical pixels.
    pub(super) scroll: f32,
    pub(super) last: Option<Image>,
    /// A new surface for another font is being built off the interface thread.
    pub(super) rebuilding: bool,
}

pub(super) struct State {
    pub(super) entries: HashMap<String, Entry>,
    pub(super) family: String,
    /// Logical size, from the preference; the surface gets it times the scale.
    pub(super) size: f32,
    pub(super) blink_on: bool,
    pub(super) last_blink: Instant,
    pub(super) frames: Rc<VecModel<TerminalFrame>>,
    /// Sessions whose first surface is being built off the interface thread.
    pub(super) building: HashSet<String>,
    /// The last size a widget reported while its surface was not ready.
    pub(super) waiting: HashMap<String, (i32, i32, f32, Skin)>,
}

thread_local! {
    pub(super) static STATE: RefCell<State> = RefCell::new(State {
        entries: HashMap::new(),
        family: String::new(),
        size: 13.0,
        blink_on: true,
        last_blink: Instant::now(),
        frames: Rc::new(VecModel::default()),
        building: HashSet::new(),
        waiting: HashMap::new(),
    });
    pub(super) static CONTEXT: RefCell<Option<(Weak<AppWindow>, Arc<Backend>)>> = const { RefCell::new(None) };
    static TIMER: Timer = Timer::default();
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    CONTEXT.with(|slot| *slot.borrow_mut() = Some((window.as_weak(), Arc::clone(&backend))));
    let frames = STATE.with(|state| Rc::clone(&state.borrow().frames));
    let store = window.global::<SessionStore>();
    store.set_terminal_frames(ModelRc::from(frames));

    store.on_surface_resized(|session, w, h, scale, dark, bg, fg| {
        resized(&session, w, h, scale, Skin::of(dark, bg, fg));
    });
    let facade = Arc::clone(&backend);
    store.on_surface_pointer(move |session, action, x, y, button, mods| {
        super::terminal_surface_input::pointer(&facade, &session, &action, x, y, button, mods);
    });

    TIMER.with(|timer| timer.start(TimerMode::Repeated, FRAME, tick));
}

/// The preferences changed: the font or the size. Every session is fitted
/// again (a zoom is a new cell, so a new grid) and repainted in full.
pub(super) fn configure(family: &str, size: f32) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.family = family.to_owned();
        state.size = size;
        for entry in state.entries.values_mut() {
            entry.dirty = true;
            entry.needs_full = true;
            entry.font.1 = -1.0;
        }
    });
    refit_all();
}

/// Something on screen may have changed: paint on the next frame.
pub(super) fn mark_dirty() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state
            .entries
            .values_mut()
            .for_each(|entry| entry.dirty = true);
    });
}

/// A key went to the session: its echo is painted the moment it arrives.
pub(super) fn typed(session: &str) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        // Typing shows the cursor at once, then the blink carries on.
        state.blink_on = true;
        state.last_blink = Instant::now();
        if let Some(entry) = state.entries.get_mut(session) {
            entry.typed = true;
        }
    });
}

/// The remote sent something. Marks everything dirty, and paints at once the
/// sessions that are waiting for the echo of a key.
pub(super) fn on_output() {
    mark_dirty();
    let waiting: Vec<String> = STATE.with(|state| {
        let state = state.borrow();
        let typed = state.entries.iter().filter(|(_, entry)| entry.typed);
        typed.map(|(session, _)| session.clone()).collect()
    });
    for session in waiting {
        paint_now(&session);
    }
}

/// Paints one session now, if it is on screen. For input that must answer at
/// once: the echo of a key, a selection that follows the mouse.
pub(super) fn paint_now(session: &str) {
    if let Some(focused) = targets().into_iter().find(|(id, _)| id == session) {
        with_entry(session, |entry| entry.dirty = true);
        render(session, focused.1);
    }
}

/// Runs something on one session's entry, if it has one.
pub(super) fn with_entry<R>(session: &str, action: impl FnOnce(&mut Entry) -> R) -> Option<R> {
    STATE.with(|state| state.borrow_mut().entries.get_mut(session).map(action))
}

/// A widget reported its physical size.
pub(super) fn resized(session: &str, width: i32, height: i32, scale: f32, skin: Skin) {
    let Some(backend) = context().map(|(_, backend)| backend) else {
        return;
    };
    ensure(session, scale);
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.building.contains(session) {
            state
                .waiting
                .insert(session.to_owned(), (width, height, scale, skin));
        }
    });
    let (family, size) = STATE.with(|state| {
        let state = state.borrow();
        (state.family.clone(), state.size)
    });
    with_entry(session, |entry| {
        entry.widget = (width.max(0) as u32, height.max(0) as u32);
        entry.scale = scale;
        entry.skin = skin;
        fit(entry, session, &family, size, &backend);
    });
}

/// A detached window was just created: gives it the last picture, and makes
/// the next paint deliver in full.
pub fn seed(window: &BlockWindow, session: &str) {
    if let Some(Some(image)) = with_entry(session, |entry| {
        entry.needs_full = true;
        entry.dirty = true;
        entry.last.clone()
    }) {
        window.set_surface_frame(image);
    }
}

fn context() -> Option<(Weak<AppWindow>, Arc<Backend>)> {
    CONTEXT.with(|slot| slot.borrow().clone())
}

/// Starts building the session's surface the first time something asks for
pub(super) fn refit(session: &str) {
    let Some((_, backend)) = context() else {
        return;
    };
    let (family, size) = STATE.with(|state| {
        let state = state.borrow();
        (state.family.clone(), state.size)
    });
    with_entry(session, |entry| {
        fit(entry, session, &family, size, &backend)
    });
}

fn refit_all() {
    let Some((_, backend)) = context() else {
        return;
    };
    let (family, size) = STATE.with(|state| {
        let state = state.borrow();
        (state.family.clone(), state.size)
    });
    let sessions: Vec<String> =
        STATE.with(|state| state.borrow().entries.keys().cloned().collect());
    for session in sessions {
        with_entry(&session, |entry| {
            fit(entry, &session, &family, size, &backend)
        });
    }
}

/// The sessions a person can see now, and whether each has the focus.
fn targets() -> Vec<(String, bool)> {
    let Some(window) = context().and_then(|(weak, _)| weak.upgrade()) else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    if window.global::<ShellStore>().get_section() == Section::Workspace {
        seen = visible_terminals();
    }
    super::detach_flow::for_each(|session, detached| {
        let kind = detached.get_kind();
        let drawn = matches!(kind, BlockKind::Terminal | BlockKind::Agent);
        if drawn && !detached.get_connecting() && detached.window().is_visible() {
            seen.push((session.to_owned(), matches!(kind, BlockKind::Terminal)));
        }
    });
    seen
}

/// One frame: paints what is dirty and on screen, once.
fn tick() {
    let now = Instant::now();
    let blinked = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let due = now.duration_since(state.last_blink) >= BLINK;
        if due {
            state.blink_on = !state.blink_on;
            state.last_blink = now;
        }
        due
    });

    let shown = targets();
    // What is not on screen waits for its return.
    STATE.with(|state| {
        for (session, entry) in state.borrow_mut().entries.iter_mut() {
            if !shown.iter().any(|(id, _)| id == session) {
                entry.needs_full = true;
            }
        }
    });

    for (session, focused) in shown {
        ensure(&session, 1.0);
        let due = with_entry(&session, |entry| {
            if entry.repaint_at.is_some_and(|at| now >= at) {
                entry.repaint_at = None;
                entry.dirty = true;
            }
            if blinked && focused {
                entry.dirty = true;
            }
            entry.dirty || entry.needs_full
        });
        if due == Some(true) {
            render(&session, focused);
        }
    }
}

/// Paints one session and delivers the picture if there is a new one.
fn render(session: &str, focused: bool) {
    let Some((_, backend)) = context() else {
        return;
    };
    // While there is no grid the connection view covers the block.
    if backend.session_status(session).is_some() {
        return;
    }
    let Some(mut screen) = backend.terminal_screen(session, focused) else {
        forget(session);
        return;
    };
    let blink_on = STATE.with(|state| state.borrow().blink_on);
    let link = super::terminal_view_flow::link_segments(session);
    decorate(&mut screen, focused, blink_on, &link);

    let painted = with_entry(session, |entry| {
        let was_full = entry.needs_full;
        entry.dirty = false;
        entry.needs_full = false;
        entry.typed = false;
        let theme = theme_for(entry.skin);
        let fresh = entry.surface.paint(&screen, &theme).map(|frame| {
            let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                frame.rgba,
                frame.width,
                frame.height,
            );
            Image::from_rgba8(pixels)
        });
        let failure = entry.surface.take_failure();
        let image = match fresh {
            Some(image) => {
                entry.last = Some(image.clone());
                Some(image)
            }
            None if was_full => entry.last.clone(),
            None => None,
        };
        (image, failure)
    });
    let Some((image, failure)) = painted else {
        return;
    };

    // A failed frame leaves the previous picture; the journal says why. The
    // sentence is fixed: no cell content, no session data.
    if let Some(failure) = failure {
        backend.journal().error(failure.message());
    }
    if let Some(image) = image {
        // A full-screen program drew for the whole area, so the breathing
        // room around the text goes away while it owns the grid: a margin
        // would steal a column and a row from its own layout.
        deliver(
            session,
            image,
            backend.terminal_key_mode(session).alt_screen,
        );
    }
}

/// The cursor follows the focus and the blink; an address under Ctrl is
/// underlined, as the classic path draws it over the grid.
fn decorate(screen: &mut Screen, focused: bool, blink_on: bool, link: &[(i32, i32, i32)]) {
    if let Some(cursor) = screen.cursor.as_mut() {
        cursor.focused = focused;
        cursor.visible = cursor.visible && (blink_on || !focused);
    }
    for &(row, start, end) in link {
        for col in start.max(0)..end {
            if (row as usize) < screen.rows && (col as usize) < screen.cols && row >= 0 {
                screen.cell_mut(row as usize, col as usize).underline = Underline::Single;
            }
        }
    }
}

/// Puts the picture where its block reads it: the row of the main window and
/// the detached window, if there is one.
fn deliver(session: &str, image: Image, full_screen: bool) {
    let frames = STATE.with(|state| Rc::clone(&state.borrow().frames));
    let row = TerminalFrame {
        session: session.into(),
        image: image.clone(),
        full_screen,
    };
    let found = (0..frames.row_count()).find(|&index| {
        frames
            .row_data(index)
            .is_some_and(|row| row.session == session)
    });
    match found {
        Some(index) => frames.set_row_data(index, row),
        None => frames.push(row),
    }
    super::detach_flow::for_each(|id, window| {
        if id == session {
            window.set_surface_frame(image.clone());
        }
    });
}

/// The session is gone: its surface and its picture go with it.
pub(super) fn forget(session: &str) {
    let frames = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.entries.remove(session);
        state.building.remove(session);
        state.waiting.remove(session);
        Rc::clone(&state.frames)
    });
    if let Some(index) = (0..frames.row_count())
        .find(|&i| frames.row_data(i).is_some_and(|row| row.session == session))
    {
        frames.remove(index);
    }
}

/// Terminal and AI blocks on screen now, as (session, focused): active tab, not
/// minimized. An AI block is never the one with the focus: nobody types there.
///
/// Here and not in `workspace_flow`, which is at its line limit, and this is
/// the only caller.
fn visible_terminals() -> Vec<(String, bool)> {
    super::workspace_flow::with_workspaces(|state| {
        state
            .tabs
            .iter()
            .filter(|tab| tab.id == state.active)
            .flat_map(|tab| tab.blocks.iter())
            .filter(|block| {
                matches!(
                    block.kind,
                    crate::ui::BlockKind::Terminal
                        | crate::ui::BlockKind::Combined
                        | crate::ui::BlockKind::Agent
                ) && !block.minimized()
            })
            .map(|block| {
                (
                    block.session.clone(),
                    state.focused.as_ref() == Some(&block.id)
                        && matches!(
                            block.kind,
                            crate::ui::BlockKind::Terminal | crate::ui::BlockKind::Combined
                        ),
                )
            })
            .collect()
    })
}
