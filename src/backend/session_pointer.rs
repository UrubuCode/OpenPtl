//! Mouse and scrollback on a session's grid.
//!
//! The grid belongs to the session, so a block in the workspace and the same block
//! in a detached window act on the same selection.

use std::sync::Arc;

use super::Backend;
use crate::libs::terminal::Emulator;
use crate::libs::terminal_links::Link;
use crate::libs::terminal_pointer::{Outcome, Pointer};
use crate::libs::terminal_search::SearchStatus;

impl Backend {
    /// Applies a pointer event and returns the text to put on the clipboard, if any.
    ///
    /// Notifies the redraw hook only when the grid actually changed, because a drag
    /// calls this for every pixel it moves.
    pub fn terminal_pointer(&self, session_id: &str, event: Pointer) -> Option<String> {
        let emulator = self.sessions.lock().ok().and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|open| Arc::clone(&open.emulator))
        });
        // An AI connection's screen is NOT a session: it keeps its own
        // emulator in `agent::screens`, with no input channel at all. Looking
        // only here is why selecting inside one of those blocks selected
        // nothing and the copy shortcut then copied nothing — the gesture
        // arrived and found no grid to act on. The fallback stays read-only
        // by construction, because that screen has nothing to write to.
        let Some(emulator) = emulator else {
            return self.agent_screen_pointer(session_id, event);
        };
        let Outcome { redraw, copy } = emulator.lock().ok()?.pointer(event);
        if redraw {
            self.redraw.notify();
        }
        copy
    }
}

/// What the search bar asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchCommand {
    /// The query changed (or the bar opened with text already in it).
    Set(String),
    Next,
    Previous,
    Close,
}

impl Backend {
    fn emulator_of(&self, session_id: &str) -> Option<Arc<std::sync::Mutex<Emulator>>> {
        self.sessions.lock().ok().and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|open| Arc::clone(&open.emulator))
        })
    }

    /// Runs a search command and returns where the walk stands.
    pub fn terminal_search(
        &self,
        session_id: &str,
        command: SearchCommand,
    ) -> Option<SearchStatus> {
        let emulator = self.emulator_of(session_id)?;
        let status = {
            let mut term = emulator.lock().ok()?;
            match command {
                SearchCommand::Set(query) => term.search_set(&query),
                SearchCommand::Next => term.search_step(true),
                SearchCommand::Previous => term.search_step(false),
                SearchCommand::Close => {
                    term.search_close();
                    SearchStatus::default()
                }
            }
        };
        self.redraw.notify();
        Some(status)
    }

    /// The address under a cell, read from the grid now.
    pub fn terminal_link_at(&self, session_id: &str, col: i32, row: i32) -> Option<Link> {
        self.emulator_of(session_id)?.lock().ok()?.link_at(col, row)
    }
}

/// A gesture the interface saw, in terms the domain understands. The interface
/// sends numbers because Slint's own enums must not reach Rust as types.
pub struct MouseGesture {
    /// 1 left, 2 middle, 3 right, 0 none.
    pub button: i32,
    /// Shift 1, alt 2, control 4.
    pub mods: i32,
    pub col: usize,
    pub row: usize,
}

impl Backend {
    /// Offers a gesture to the program running in the terminal.
    ///
    /// Returns `true` when the program took it, in which case the interface
    /// must do nothing else: a click that both reached `htop` and started a
    /// selection would be two actions for one press.
    ///
    /// Whether the program wants the mouse at all is its decision, carried in
    /// the terminal modes, so that question is answered here and not in the
    /// interface, which has no business knowing about `TermMode`.
    pub fn terminal_mouse(&self, session_id: &str, kind: &str, g: MouseGesture) -> bool {
        use crate::libs::terminal_mouse::{Button, Gesture, Modifiers, Routing};

        let button = match g.button {
            1 => Some(Button::Left),
            2 => Some(Button::Middle),
            3 => Some(Button::Right),
            _ => None,
        };
        let gesture = match kind {
            // A press or a release without a button is not a gesture; the
            // interface sends 0 for the wheel and for events with no button.
            "press" => match button {
                Some(button) => Gesture::Press(button),
                None => return false,
            },
            "release" => match button {
                Some(button) => Gesture::Release(button),
                None => return false,
            },
            "move" => Gesture::Move { held: button },
            "wheel-up" => Gesture::Wheel { up: true },
            "wheel-down" => Gesture::Wheel { up: false },
            _ => return false,
        };
        let mods = Modifiers {
            shift: g.mods & 1 != 0,
            alt: g.mods & 2 != 0,
            control: g.mods & 4 != 0,
        };

        let Ok(sessions) = self.sessions.lock() else {
            return false;
        };
        let Some(open) = sessions.get(session_id) else {
            return false;
        };
        let mode = match open.emulator.lock() {
            Ok(emulator) => emulator.mode(),
            Err(_) => return false,
        };
        let routing = match open.mouse.lock() {
            Ok(mut encoder) => encoder.route(mode, gesture, mods, g.col, g.row),
            Err(_) => return false,
        };
        drop(sessions);

        match routing {
            Routing::Local => false,
            // The program owns the mouse but this gesture carries nothing:
            // motion inside one cell, or a column the encoding cannot express.
            // Taken, so the interface does not act on it either.
            Routing::Swallow => true,
            Routing::Send(bytes) => {
                self.session_send(session_id, bytes.as_slice().to_vec());
                true
            }
        }
    }

    /// Forgets the last reported cell, so the next move is reported even if it
    /// lands where the pointer was when it left.
    pub fn terminal_mouse_left(&self, session_id: &str) {
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(open) = sessions.get(session_id) {
                if let Ok(mut encoder) = open.mouse.lock() {
                    encoder.reset();
                }
            }
        }
    }
}
