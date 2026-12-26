//! How the extension becomes an application.
//!
//! The person opens Applications in the OpenPtl window, makes a code for
//! the extension, and pastes it in. The code binds the key the channel
//! already proved to the entry the person named and gave permissions to,
//! and is then spent. `libs/models/enrolment.rs` holds the reasoning
//! behind the code itself; this file is only the browser's way in.
//!
//! # Why the same code as the MCP bridge
//!
//! Because an application is an application. The extension used to arrive
//! through its own ceremony — a commitment, a revealed salt and a six
//! digit code derived from both — which proved the same thing by a second
//! mechanism that only one caller ever used. One way in means one place
//! where enrolment can be got wrong, and the Applications screen lists
//! every client the same way whatever it is.
//!
//! # Why it is not rate limited
//!
//! A code is 16 symbols out of an alphabet of 32: 80 bits, spent on first
//! use, dead after ten minutes. Guessing is not the attack this has to
//! survive, and a lockout here would be a way to stop the person enrolling
//! by burning attempts on their behalf.

use serde_json::json;

use super::items::Answer;
use super::BrowserLink;
use crate::libs::app_identity;
use crate::libs::browser_channel::PublicBytes;

impl BrowserLink {
    /// Spends `code` for the key this channel proved.
    ///
    /// **Never fails the channel.** A wrong code is somebody mistyping
    /// sixteen characters, and on this channel an `Err` is a protocol
    /// break that tears the connection down -- so a typo cost a reconnect
    /// before the person could try again. It answers a code instead.
    ///
    /// Invalid and already spent are the SAME answer: telling them apart
    /// would say which codes once existed.
    ///
    /// Answers the grant the person had already prepared, so the extension
    /// can say what it may do without a second round trip — and so it never
    /// has to guess, which is what sends a client probing every route.
    ///
    /// A locked vault is NOT folded into `invalid_code`, even though both
    /// are refusals: the codes live inside the vault, so a closed one
    /// refuses every code including the right one. Saying "wrong code"
    /// there would send the person to retype sixteen correct characters.
    /// It leaks nothing either — whether the vault is open is already the
    /// first thing this channel answers.
    pub(super) fn enrol(&self, key: &PublicBytes, code: &str) -> Answer {
        if !self.is_open() {
            return ("enrol_failed", json!({ "error": "vault_locked" }));
        }
        let spent = self
            .vault()
            .and_then(|mut vault| vault.enrolment_spend(code.trim(), &app_identity::hex(key)));
        let Ok(app) = spent else {
            return ("enrol_failed", json!({ "error": "invalid_code" }));
        };
        self.journal.info(format!(
            "Extension enrolled as \"{}\", key {}",
            app.label, app.key
        ));
        (
            "enrolled",
            json!({
                "label": app.label,
                "scopes": app.scopes,
            }),
        )
    }
}
