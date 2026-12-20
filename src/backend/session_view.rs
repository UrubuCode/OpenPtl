//! Reading and input of an open session: cursor, kind and paste.
//!
//! Separate from `sessions`, which already handles the lifecycle and went
//! past the line limit. Only what the interface queries or sends goes here.

use std::sync::Arc;

use super::sessions::SessionState;
use super::Backend;

impl Backend {
    /// Where the session's cursor is, as (column, row).
    pub fn terminal_cursor(&self, session_id: &str) -> (i32, i32) {
        let emulator = {
            let Ok(sessions) = self.sessions.lock() else {
                return (0, 0);
            };
            match sessions.get(session_id) {
                Some(open) => Arc::clone(&open.emulator),
                None => return (0, 0),
            }
        };

        emulator.lock().map(|term| term.cursor()).unwrap_or((0, 0))
    }
}

impl Backend {
    /// Is the session browsing only, with no shell?
    ///
    /// Decides the block's kind: an SFTP-only profile opens a file browser,
    /// not a terminal.
    pub fn session_is_browsing(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(session_id).map(|open| open.browse))
            .unwrap_or(false)
    }

    /// Is the session ready to receive an SFTP request?
    ///
    /// Different from `session_is_browsing`, which answers for INTENT: that
    /// one is a flag recorded at opening and is already true before the
    /// handshake. Mixing the two up is what made the browser ask for the
    /// listing the instant the block was born, get "the connection is still
    /// opening", and never try again.
    pub fn session_is_live(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions.get(session_id).map(|open| {
                    matches!(
                        open.state,
                        SessionState::Open(_) | SessionState::Browsing(_)
                    )
                })
            })
            .unwrap_or(false)
    }
    /// Does the profile only do file transfer?
    ///
    /// Read from the profile and not the session: the block opens before the
    /// handshake finishes, so the state is still `Connecting`.
    pub fn profile_is_browsing(&self, profile_id: &str) -> bool {
        self.connection(profile_id)
            .map(|profile| {
                // Asks the protocol table, not two fixed names: when RDP
                // arrives, "files only" must keep meaning "none of the
                // protocols opens a terminal".
                let supported = profile.protocols.clone();
                crate::libs::protocols::has_files(&supported)
                    && !crate::libs::protocols::has_shell(&supported)
            })
            .unwrap_or(false)
    }
}

impl Backend {
    /// Pastes text into the session, bracketed when the remote program asked.
    ///
    /// Bracketed paste is for safety, not comfort: wrapped in
    /// `ESC[200~`/`ESC[201~`, the shell treats the content as text and does
    /// NOT execute it, even if it carries a line break. Without it, pasting
    /// something that ends in a newline runs the command without the user
    /// confirming.
    pub fn session_paste(&self, id: &str, bytes: Vec<u8>) {
        let emulator = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(id).map(|open| Arc::clone(&open.emulator)));
        let bracketed = emulator
            .and_then(|term| term.lock().ok().map(|term| term.bracketed_paste()))
            .unwrap_or(false);

        if !bracketed {
            self.session_send(id, bytes);
            return;
        }

        let mut payload = Vec::with_capacity(bytes.len() + 12);
        payload.extend_from_slice(b"\x1b[200~");
        payload.extend_from_slice(&bytes);
        payload.extend_from_slice(b"\x1b[201~");
        self.session_send(id, payload);
    }
}

impl Backend {
    /// The visible screen of a session, marks and cursor included, for the
    /// rasteriser. `None` when the session does not exist (a closed one is
    /// not an error: the interface asks on every frame).
    pub fn terminal_screen(
        &self,
        session_id: &str,
        focused: bool,
    ) -> Option<crate::libs::terminal_render::Screen> {
        let emulator = self.sessions.lock().ok().and_then(|sessions| {
            sessions
                .get(session_id)
                .map(|open| Arc::clone(&open.emulator))
        })?;
        // `screen_cached` and not `screen_focused`: the cached one re-reads
        // only the columns alacritty reports as damaged, and recomputes the
        // selection and search marks only for those rows. The full read was
        // what made this cost the whole grid on every byte that arrived.
        //
        // It needs `&mut`, which the lock gives. The clone that follows is a
        // memcpy of the cells, not a re-read of the grid — the expensive half
        // is what the cache removes. Handing the screen out by reference
        // would mean holding the session lock while painting.
        let mut term = emulator.lock().ok()?;
        Some(term.screen_cached(focused).clone())
    }
}
