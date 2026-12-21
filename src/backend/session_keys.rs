//! What the keyboard needs to know about a session: the modes its program set.

use std::sync::Arc;

use super::Backend;
use crate::libs::terminal::Emulator;
use crate::libs::terminal_keys::KeyMode;
use crate::libs::terminal_pointer::Pointer;

impl Backend {
    fn emulator_for_keys(&self, session_id: &str) -> Option<Arc<std::sync::Mutex<Emulator>>> {
        self.sessions.lock().ok().and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|open| Arc::clone(&open.emulator))
        })
    }

    /// The key modes of a session. A session that is gone gets the defaults.
    pub fn terminal_key_mode(&self, session_id: &str) -> KeyMode {
        self.emulator_for_keys(session_id)
            .and_then(|emulator| {
                emulator
                    .lock()
                    .ok()
                    .map(|emulator| KeyMode::from_term(emulator.mode()))
            })
            .unwrap_or_default()
    }

    /// Scrolls the history by one screen, leaving one line of overlap as
    /// xterm.js does (`CoreBrowserTerminal.ts:883`: `rows - 1`).
    pub fn terminal_scroll_page(&self, session_id: &str, up: bool) {
        let Some(emulator) = self.emulator_for_keys(session_id) else {
            return;
        };
        let Ok(mut emulator) = emulator.lock() else {
            return;
        };
        let page = emulator.page_lines();
        let outcome = emulator.pointer(Pointer::Scroll(if up { page } else { -page }));
        drop(emulator);
        if outcome.redraw {
            self.redraw.notify();
        }
    }
}
