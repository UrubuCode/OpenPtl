//! The state of a session, as the interface needs to see it.
//!
//! Kept out of `sessions.rs`, which opens and maintains: the transitions are
//! there, the reading is here. The file also no longer fit the line limit.

use super::sessions::SessionState;
use super::Backend;

impl Backend {
    /// State text for when the session has no grid yet.
    ///
    /// `None` when it is open: then the grid is in charge.
    pub fn session_status(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        match &sessions.get(session_id)?.state {
            SessionState::Connecting => Some("Connecting...".to_string()),
            SessionState::AwaitingHost(text) => Some(text.clone()),
            SessionState::Failed(reason) => Some(format!("Could not connect: {}", reason)),
            // With no grid to draw, the state is the only content the files
            // block has to show while nothing has been listed.
            SessionState::Browsing(_) => None,
            SessionState::Open(_) => None,
        }
    }

    /// Where the session stands, so the block knows what to draw.
    ///
    /// Text and not an enum: it crosses into Slint, and an enum repeated on
    /// both sides would cost more in keeping them in step than the comparison
    /// it avoids. A session that does not exist returns empty — it is the
    /// block that does not have one yet.
    pub fn session_phase(&self, session_id: &str) -> &'static str {
        let Ok(sessions) = self.sessions.lock() else {
            return "";
        };

        match sessions.get(session_id).map(|open| &open.state) {
            Some(SessionState::Connecting) => "connecting",
            Some(SessionState::AwaitingHost(_)) => "challenge",
            Some(SessionState::Failed(_)) => "failed",
            Some(SessionState::Open(_)) | Some(SessionState::Browsing(_)) => "ready",
            None => "",
        }
    }
}

impl Backend {
    /// Which profile a session came from.
    ///
    /// Needed to repeat the connection after the user confirms the host:
    /// the confirmation arrives with the SESSION id, and connecting asks for
    /// the PROFILE's.
    pub fn session_profile(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        Some(sessions.get(session_id)?.profile_id.clone())
    }
}
