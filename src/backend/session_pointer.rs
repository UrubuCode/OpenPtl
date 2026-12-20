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
        })?;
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
