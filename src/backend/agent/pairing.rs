//! A bridge nobody knows asks for itself to be paired.
//!
//! The person used to make a code in the window, copy a command and register
//! the client a second time. Now the first call of an unknown key puts the
//! request in the window by itself, and answers at once with a short code the
//! AI can show in its conversation. Comparing the two is how the person knows
//! the request on screen is the one they caused.
//!
//! What a yes buys is being recognised, and nothing else: no permission and
//! no server. Each of those is still asked for, and answered, on its own.
//!
//! Any program of this user can open the channel, so the dialog is never
//! something a program can repeat at will: one request at a time, and a
//! pause after a no.

use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::connections::Stop;
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{Client, Refusal};
use super::AgentLink;
use crate::libs::models::{App, KIND_MCP};

/// How long nobody may ask again after a request the person did not approve.
const PAUSE: Duration = Duration::from_secs(60);
/// The window a freshly paired application starts with, as a permission
/// asked at runtime does.
const FIRST_WINDOW_SECONDS: i64 = 3600;

const BUSY: &str = "Another pairing request is waiting in the OpenPtl window. Try again after \
                    the user answers it.";
const NOT_APPROVED: &str = "The user did not approve pairing this application. Do not insist: ask \
                            them before trying again in a minute.";

/// The request on screen, and the pause after the last one.
#[derive(Default)]
pub(super) struct Pairing {
    pending: Option<String>,
    quiet_until: Option<Instant>,
}

/// What both sides show: short enough to compare at a glance.
fn code_of(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    format!(
        "{:02X}{:02X}-{:02X}{:02X}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

fn offered(key: &str) -> Refusal {
    Refusal(format!(
        "This application is not paired with OpenPtl yet. A pairing request is open in the \
         OpenPtl window with code {}. Show that code to the user, ask them to approve it there, \
         then call the tool again.",
        code_of(key)
    ))
}

impl AgentLink {
    /// `None` when there is nothing to pair: the application is known, or the
    /// vault is closed and the request will say so itself.
    pub(super) fn offer_pairing(self: &Arc<Self>, client: &Client) -> Option<Refusal> {
        let vault_lock = {
            let vault = self.vault().ok()?;
            let signal = vault.lock_signal().ok()?;
            if vault.apps().ok()?.find(&client.key).is_some() {
                return None;
            }
            signal
        };
        let mut pairing = self.pairing();
        if let Some(pending) = &pairing.pending {
            return Some(if *pending == client.key {
                offered(&client.key)
            } else {
                Refusal::from(BUSY)
            });
        }
        if pairing
            .quiet_until
            .is_some_and(|until| Instant::now() < until)
        {
            return Some(Refusal::from(NOT_APPROVED));
        }
        pairing.pending = Some(client.key.clone());
        drop(pairing);

        // Waits on its own: the call that caused it is answered now, so the
        // code reaches the conversation while the dialog is still open.
        let stop = Stop {
            call: client.gone.clone(),
            access: self.cut_signal(),
            vault: vault_lock,
        };
        let link = Arc::clone(self);
        let (key, agent) = (client.key.clone(), client.agent.clone());
        tokio::spawn(async move {
            let kind = QuestionKind::Pairing {
                code: code_of(&key),
            };
            let answer = link
                .questions
                .ask(kind, "", &agent, &key, ASK_LIMIT, &stop)
                .await;
            let paired = answer.is_ok() && link.pair(&key, &agent);
            let mut pairing = link.pairing();
            pairing.pending = None;
            pairing.quiet_until = (!paired).then(|| Instant::now() + PAUSE);
        });
        Some(offered(&client.key))
    }

    /// Writes the application, holding nothing.
    fn pair(&self, key: &str, agent: &str) -> bool {
        let saved = self.vault().and_then(|mut vault| {
            vault.app_save(App {
                key: key.to_string(),
                label: agent.to_string(),
                kind: KIND_MCP.to_string(),
                allowed_until: chrono::Utc::now().timestamp() + FIRST_WINDOW_SECONDS,
                ..App::default()
            })
        });
        match saved {
            Ok(_) => {
                self.changes
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.journal.info(format!("Application paired: {agent}"));
                true
            }
            Err(error) => {
                self.journal
                    .warning(format!("Pairing was not saved: {error}"));
                false
            }
        }
    }

    fn pairing(&self) -> MutexGuard<'_, Pairing> {
        self.pairing
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    #[cfg(test)]
    pub(super) fn pairing_pending(&self) -> bool {
        self.pairing().pending.is_some()
    }
}
