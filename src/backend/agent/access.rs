//! Permissions an application asks for while it is running.
//!
//! The standing grant is what the person set in the window. This is the
//! other half: an application that needs one more thing for one task
//! asks, instead of them going to configure it before knowing it was
//! needed.

use std::sync::atomic::Ordering;

use serde_json::json;

use super::connections::Stop;
use super::escalate::{Want, NOT_AGAIN};
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{Answer, Client, Refusal};
use super::AgentLink;
use crate::libs::cancel::CancelToken;

/// How long an escalation lasts when the grant had no window yet.
///
/// An hour, the same default the window offers: a permission asked for
/// one task must not outlive the afternoon.
const DEFAULT_WINDOW_SECONDS: i64 = 3600;

impl AgentLink {
    /// Permissions asked for at runtime, rather than configured ahead.
    ///
    /// The standing grant is what the person set in the window. This is
    /// the other half: an application that needs one more thing for one
    /// task can ask, and they answer once, in front of the request, with
    /// the exact words of what it reaches.
    ///
    /// Only scopes this build knows, and never one already held: asking
    /// for what it already has would put a question on screen that means
    /// nothing, which is how people learn to click yes.
    pub(super) async fn ask_access(
        &self,
        client: &Client,
        scopes: Vec<String>,
        call: CancelToken,
    ) -> Answer {
        // `enrolled` and not `grant_of`: asking for a window must not be
        // behind the window. See `enrolled` for what that cost.
        let (_, signal) = self.enrolled(client)?;
        let stop = Stop {
            call,
            access: self.cut_signal(),
            vault: signal,
        };

        let asked = crate::permissions::clean(&crate::permissions::migrate(&scopes));
        if asked.is_empty() {
            return Err(Refusal::from(
                "None of those permissions exist in this version of OpenPtl.",
            ));
        }
        // One escalation at a time: a second call waits and reads what the
        // first one got, instead of asking the same thing again.
        let _turn = self.escalation.turn(&stop).await?;
        let held = self.app_of(&client.key);
        // Out of its window: a yes brings back everything it held.
        let renews = held.as_ref().is_some_and(|app| !app.active());
        let wanted: Vec<String> = asked
            .into_iter()
            .filter(|id| !held.as_ref().map(|app| app.allows(id)).unwrap_or(false))
            .collect();
        if wanted.is_empty() {
            return Ok(json!({ "granted": true, "already": true }));
        }

        let subjects: Vec<Want> = wanted.iter().cloned().map(Want::Scope).collect();
        let missing = format!("Missing permission: {}.", wanted.join(", "));
        if self.escalation.is_quiet(&client.key, &subjects) {
            return Err(Refusal(format!("{NOT_AGAIN} {missing}")));
        }
        let kind = QuestionKind::Scopes {
            ids: wanted.clone(),
            renews,
        };
        let asked = self
            .questions
            .ask(kind, "", &client.agent, &client.key, ASK_LIMIT, &stop)
            .await;
        if let Err(reason) = asked {
            self.escalation.silence(&client.key, subjects);
            return Err(Refusal(format!("{reason} {missing}")));
        }
        // Switched off, forgotten or locked while the question was on screen.
        self.enrolled(client)?;

        // The answer is written against the PROVED key, never against the
        // name the application sent: that name is the one thing here a
        // hostile program would copy.
        self.grant(&client.key, &wanted)?;
        self.changes.fetch_add(1, Ordering::Relaxed);
        Ok(json!({ "granted": true, "scopes": wanted }))
    }

    /// Writes granted scopes, and starts the window if there is none.
    ///
    /// An escalation that left `allowed_until` at zero would make a
    /// permission asked for one task last forever, which is exactly what
    /// the window exists to stop.
    fn grant(&self, key: &str, scopes: &[String]) -> Result<(), Refusal> {
        let mut vault = self.vault()?;
        let mut app =
            vault
                .apps()?
                .find(key)
                .cloned()
                .unwrap_or_else(|| crate::libs::models::App {
                    key: key.to_string(),
                    kind: crate::libs::models::KIND_MCP.to_string(),
                    ..Default::default()
                });
        for id in scopes {
            if !app.scopes.iter().any(|held| held == id) {
                app.scopes.push(id.clone());
            }
        }
        // A window in the PAST is as good as none, and used to be left
        // exactly as it was: the scope was written, the answer said
        // "granted", and the very next call was refused with `LAPSED`
        // against the same expired clock. Zero was the only value this
        // replaced, so an application could be granted something it
        // could never use.
        //
        // A window still running is left alone. Pushing it forward on
        // every escalation would let an application keep itself
        // authorized by asking, which is the one thing the window is
        // for; the person extends it in the window, not the caller.
        let now = chrono::Utc::now().timestamp();
        if app.allowed_until == 0 || app.allowed_until <= now {
            app.allowed_until = now + DEFAULT_WINDOW_SECONDS;
        }
        vault.app_save(app)?;
        Ok(())
    }

    pub(super) fn app_of(&self, key: &str) -> Option<crate::libs::models::App> {
        self.vault().ok()?.apps().ok()?.find(key).cloned()
    }
}
