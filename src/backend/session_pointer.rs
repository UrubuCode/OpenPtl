//! Mouse and scrollback on a session's grid.
//!
//! The grid belongs to the session, so a block in the workspace and the same block
//! in a detached window act on the same selection.

use std::sync::Arc;

use super::Backend;
use crate::libs::terminal_pointer::{Outcome, Pointer};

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
        })?;
        let Outcome { redraw, copy } = emulator.lock().ok()?.pointer(event);
        if redraw {
            self.redraw.notify();
        }
        copy
    }
}
