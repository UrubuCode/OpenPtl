//! What the terminal surface draws besides the grid: its font and zoom, the
//! search bar and the address under the pointer.
//!
//! Writes the font and overlay half of `SessionStore`. Rust is the one
//! source: a detached window cannot read the main window's globals, so every
//! change is pushed to each of them, and a window that is born later is
//! brought up to date by `apply_to_block`.
//!
//! The font and the size are device preferences (`libs/preferences.rs`), and
//! zoom is nothing but the size changing. It reaches the remote PTY with no
//! code here: a new size is a new cell, and `TerminalView` reports the cell
//! to `terminal-resized`, which turns it into columns and rows.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use super::{AppWindow, BlockWindow, LinkSegment, SelectOption, SessionStore, TerminalOverlay};
use crate::backend::{Backend, SearchCommand};
use crate::libs::preferences::{self, TERMINAL_SIZE_DEFAULT, TERMINAL_SIZE_MAX, TERMINAL_SIZE_MIN};
use crate::libs::terminal_fonts;
use crate::libs::terminal_links::safe_url;

/// What is on the overlay now, in plain Rust.
#[derive(Default, Clone)]
struct OverlayState {
    search_session: String,
    search_open: bool,
    search_serial: i32,
    search_current: i32,
    search_total: i32,
    link_session: String,
    link: Vec<(i32, i32, i32)>,
    /// The last cell asked about, so a pointer that moves inside one cell does
    /// not scan the grid again.
    last_hover: Option<(String, i32, i32)>,
}

thread_local! {
    static WINDOW: RefCell<Option<Weak<AppWindow>>> = const { RefCell::new(None) };
    static OVERLAY: RefCell<OverlayState> = RefCell::new(OverlayState::default());
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    WINDOW.with(|slot| *slot.borrow_mut() = Some(window.as_weak()));
    apply(window);

    let store = window.global::<SessionStore>();
    let handle = window.as_weak();
    store.on_terminal_zoom_in(move || step_size(&handle, 1));
    let handle = window.as_weak();
    store.on_terminal_zoom_out(move || step_size(&handle, -1));
    let handle = window.as_weak();
    store.on_terminal_zoom_reset(move || set_size(&handle, 0));

    let handle = window.as_weak();
    store.on_terminal_font_chosen(move |family| {
        let _ = preferences::set_terminal_font(family.to_string());
        if let Some(window) = handle.upgrade() {
            apply(&window);
        }
    });

    // Stored only when it is not the default, so a later change of the default
    // reaches whoever never chose one.
    let handle = window.as_weak();
    store.on_terminal_thickness_chosen(move |id| {
        let stored = if id == preferences::TERMINAL_THICKNESS_DEFAULT
            || !preferences::TERMINAL_THICKNESS
                .iter()
                .any(|(step, _)| *step == id.as_str())
        {
            String::new()
        } else {
            id.to_string()
        };
        let _ = preferences::set_terminal_thickness(stored);
        if let Some(window) = handle.upgrade() {
            apply(&window);
        }
    });

    // Which renderer draws the terminal. The classic path stops publishing
    // its grid while the new one is in force, so switching back publishes
    // once; the new path is brought up to date by `configure` in `apply`.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_terminal_renderer_chosen(move |id| {
        let stored = if id == preferences::TERMINAL_RENDERER_SURFACE {
            preferences::TERMINAL_RENDERER_SURFACE
        } else {
            ""
        };
        let _ = preferences::set_terminal_renderer(stored.to_owned());
        if let Some(window) = handle.upgrade() {
            apply(&window);
            super::session_flow::republish(&window, &facade);
        }
    });

    // The search shortcut acts on the session the user is working in.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_terminal_search(move || {
        if let Some(window) = handle.upgrade() {
            let session = window.global::<SessionStore>().get_active().to_string();
            open_search(&facade, &session);
        }
    });

    // Reading every font file on the machine is not for the event loop.
    let handle = window.as_weak();
    std::thread::spawn(move || {
        let families = terminal_fonts::installed_monospaced();
        let _ = handle.upgrade_in_event_loop(move |window| {
            let options: Vec<SelectOption> = families
                .into_iter()
                .map(|name| SelectOption {
                    id: name.as_str().into(),
                    label: name.as_str().into(),
                })
                .collect();
            window
                .global::<SessionStore>()
                .set_terminal_fonts(ModelRc::new(VecModel::from(options)));
        });
    });
}

/// Writes the preferences into the store and every detached window.
fn apply(window: &AppWindow) {
    let preferences = preferences::load();
    let family = if preferences.terminal_font.is_empty() {
        terminal_fonts::default_family().to_owned()
    } else {
        preferences.terminal_font.clone()
    };
    let store = window.global::<SessionStore>();
    store.set_terminal_font(family.as_str().into());
    store.set_terminal_font_label(family.as_str().into());
    store.set_terminal_font_size(preferences.terminal_size_px() as f32);
    store.set_terminal_thickness(preferences.terminal_thickness_id().into());
    store.set_terminal_boost(preferences.terminal_boost_px());
    let surface = preferences.terminal_uses_surface();
    store.set_terminal_surface(surface);
    super::terminal_surface_flow::configure(
        surface,
        &family,
        preferences.terminal_size_px() as f32,
    );
    publish(window);
}

fn step_size(handle: &Weak<AppWindow>, delta: i32) {
    let current = preferences::load().terminal_size_px() as i32;
    let next = (current + delta).clamp(TERMINAL_SIZE_MIN as i32, TERMINAL_SIZE_MAX as i32);
    set_size(handle, next as u32);
}

/// Zero is the default and is stored as zero, so a later change of the
/// default reaches whoever never chose one.
fn set_size(handle: &Weak<AppWindow>, size: u32) {
    let stored = if size == TERMINAL_SIZE_DEFAULT {
        0
    } else {
        size
    };
    let _ = preferences::set_terminal_size(stored);
    if let Some(window) = handle.upgrade() {
        apply(&window);
    }
}

/// Zoom from the mouse wheel, which has no window of its own to hand over.
fn zoom_from_wheel(delta: i32) {
    if let Some(handle) = WINDOW.with(|slot| slot.borrow().clone()) {
        step_size(&handle, delta);
    }
}

/// A window that was just born takes the font and overlay in force.
pub fn apply_to_block(window: &BlockWindow) {
    let Some(main) = WINDOW.with(|slot| slot.borrow().as_ref().and_then(|weak| weak.upgrade()))
    else {
        return;
    };
    let store = main.global::<SessionStore>();
    window.set_terminal_font(store.get_terminal_font());
    window.set_terminal_font_size(store.get_terminal_font_size());
    window.set_terminal_boost(store.get_terminal_boost());
    window.set_terminal_surface(store.get_terminal_surface());
    window.set_overlay(store.get_terminal_overlay());
}

/// Builds the overlay from the Rust state and gives it to every window.
fn publish(window: &AppWindow) {
    let overlay = OVERLAY.with(|state| to_overlay(&state.borrow()));
    let store = window.global::<SessionStore>();
    store.set_terminal_overlay(overlay);
    // The new path paints the address underline into its picture.
    super::terminal_surface_flow::mark_dirty();

    super::detach_flow::for_each(|_, detached| apply_to_block(detached));
}

fn publish_now() {
    if let Some(window) = WINDOW.with(|slot| slot.borrow().as_ref().and_then(|weak| weak.upgrade()))
    {
        publish(&window);
    }
}

fn to_overlay(state: &OverlayState) -> TerminalOverlay {
    let segments: Vec<LinkSegment> = state
        .link
        .iter()
        .map(|&(row, start, end)| LinkSegment { row, start, end })
        .collect();
    TerminalOverlay {
        search_session: SharedString::from(state.search_session.as_str()),
        search_open: state.search_open,
        search_serial: state.search_serial,
        search_current: state.search_current,
        search_total: state.search_total,
        link_session: SharedString::from(state.link_session.as_str()),
        link_segments: ModelRc::new(VecModel::from(segments)),
    }
}

/// Opens the search bar over a session, or puts the caret back if it is open.
pub fn open_search(backend: &Backend, session: &str) {
    if session.is_empty() {
        return;
    }
    OVERLAY.with(|state| {
        let mut state = state.borrow_mut();
        // One search at a time: opening it elsewhere closes the other.
        if state.search_open && state.search_session != session {
            backend.terminal_search(&state.search_session, SearchCommand::Close);
            state.search_current = 0;
            state.search_total = 0;
        }
        state.search_session = session.to_owned();
        state.search_open = true;
        state.search_serial += 1;
    });
    publish_now();
}

/// Gestures that are not selection or scrolling. Returns whether it took the
/// action, so the caller carries on with the ones it knows.
pub fn handle(backend: &Backend, session: &str, action: &str, col: i32, row: i32) -> bool {
    if let Some(query) = action.strip_prefix("search:") {
        search(backend, session, SearchCommand::Set(query.to_owned()));
        return true;
    }
    match action {
        "search-next" => search(backend, session, SearchCommand::Next),
        "search-prev" => search(backend, session, SearchCommand::Previous),
        "search-close" => search(backend, session, SearchCommand::Close),
        "hover" => hover(backend, session, col, row),
        "hover-clear" => clear_hover(),
        "link" => open_link(backend, session, col, row),
        "zoom-in" => zoom_from_wheel(1),
        "zoom-out" => zoom_from_wheel(-1),
        _ => return false,
    }
    true
}

fn search(backend: &Backend, session: &str, command: SearchCommand) {
    let closing = command == SearchCommand::Close;
    let status = backend
        .terminal_search(session, command)
        .unwrap_or_default();
    OVERLAY.with(|state| {
        let mut state = state.borrow_mut();
        state.search_session = session.to_owned();
        state.search_open = !closing;
        state.search_current = status.current as i32;
        state.search_total = status.total as i32;
    });
    publish_now();
}

fn hover(backend: &Backend, session: &str, col: i32, row: i32) {
    let same =
        OVERLAY.with(|state| state.borrow().last_hover == Some((session.to_owned(), col, row)));
    if same {
        return;
    }
    let link = backend.terminal_link_at(session, col, row);
    let changed = OVERLAY.with(|state| {
        let mut state = state.borrow_mut();
        state.last_hover = Some((session.to_owned(), col, row));
        let segments: Vec<(i32, i32, i32)> = link
            .iter()
            .flat_map(|link| link.segments.iter())
            .map(|segment| (segment.row, segment.start, segment.end))
            .collect();
        let changed = state.link != segments || state.link_session != session;
        state.link = segments;
        state.link_session = session.to_owned();
        changed
    });
    if changed {
        publish_now();
    }
}

fn clear_hover() {
    let had = OVERLAY.with(|state| {
        let mut state = state.borrow_mut();
        state.last_hover = None;
        let had = !state.link.is_empty();
        state.link.clear();
        had
    });
    if had {
        publish_now();
    }
}

/// Opens the address under a cell in the system browser.
///
/// The interface sends a CELL and never a string: the address is read from
/// the grid here, at the moment of the click, and goes through `safe_url`
/// before anything touches the system.
fn open_link(backend: &Backend, session: &str, col: i32, row: i32) {
    clear_hover();
    let Some(link) = backend.terminal_link_at(session, col, row) else {
        return;
    };
    open_url(&link.url);
}

/// Hands an address to the platform opener.
///
/// `open::that_detached` runs no shell and builds no command line from the
/// text: on Windows the target travels in an environment variable to a fixed
/// PowerShell script (and, failing that, as one argument to `explorer.exe`),
/// on macOS as the single argument of `open`, on Linux as the single argument
/// of `xdg-open` (behind `--` where the launcher supports it, and otherwise a
/// leading dash is neutralised by the crate). The scheme was already restricted to http(s) and
/// the characters to printable ASCII, so there is nothing for any of them to
/// parse as an option or a second command.
fn open_url(url: &str) -> bool {
    let Some(url) = safe_url(url) else {
        return false;
    };
    open::that_detached(url).is_ok()
}

/// The address under the pointer on this session, as (row, start, end) in
/// cells, for the new path to underline in its picture.
pub(super) fn link_segments(session: &str) -> Vec<(i32, i32, i32)> {
    OVERLAY.with(|state| {
        let state = state.borrow();
        if state.link_session == session {
            state.link.clone()
        } else {
            Vec::new()
        }
    })
}
