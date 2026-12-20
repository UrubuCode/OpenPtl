//! Password of a login that does not belong to the open site: the user
//! confirms in the application window.
//!
//! The extension lists the whole vault, so that search works, but only names
//! and usernames.
//!
//! This barrier alone does NOT stop a compromised extension from taking
//! everything: the origin comes inside the request, and the listing already
//! hands out the addresses of each login, so each password can be asked for by
//! quoting the item's own origin and passing the check. What closes that door
//! is the burst limit in `burst.rs`; here only the wrong-site case is settled.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use super::items::{Answer, NOT_FOUND};
use super::BrowserLink;
use crate::libs::browser_channel::PublicBytes;
use crate::libs::models::SiteLogin;

/// Time to answer in the window.
const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);
/// After the yes, it holds for this login for a short while: going to the
/// application closes the extension's window, and the user needs to be able to
/// come back and copy.
const GRANT_LIMIT: Duration = Duration::from_secs(60);

pub(super) struct Approval {
    key: PublicBytes,
    item: String,
    /// Name and username of the login, for the user to recognize.
    label: String,
    granted: bool,
    since: Instant,
}

impl Approval {
    fn expired(&self) -> bool {
        let limit = if self.granted { GRANT_LIMIT } else { ASK_LIMIT };
        self.since.elapsed() > limit
    }
}

impl BrowserLink {
    /// Delivers if it was already allowed; otherwise asks, and the extension asks again.
    pub(super) fn reveal_any(&self, key: &PublicBytes, item: &str) -> Result<Answer> {
        let Ok(login) = self.vault()?.site_login(item) else {
            return Ok(NOT_FOUND);
        };
        let mut slot = self.lock_approval()?;
        let same = |asked: &Approval| asked.key == *key && asked.item == item;
        match slot.as_ref() {
            Some(asked) if same(asked) && asked.granted => {
                drop(slot);
                self.disclose(&login)
            }
            Some(asked) if same(asked) => Ok(WAITING),
            // One request at a time: another one does not replace what is on screen.
            Some(asked) if !asked.granted => Ok(("busy", Value::Null)),
            _ => {
                let label = match login.username.as_str() {
                    "" => login.title.clone(),
                    username => format!("{} ({username})", login.title),
                };
                *slot = Some(Approval {
                    key: *key,
                    item: item.to_string(),
                    label,
                    granted: false,
                    since: Instant::now(),
                });
                Ok(WAITING)
            }
        }
    }

    fn disclose(&self, login: &SiteLogin) -> Result<Answer> {
        self.idle.touch();
        self.journal.info(format!(
            "Login delivered to the browser with confirmation: {}",
            login.title
        ));
        let code = match login.totp.is_empty() {
            true => Value::Null,
            false => self.code_of(login)?,
        };
        let dados = json!({
            "username": login.username,
            "password": login.password.expose(),
            "code": code,
        });
        Ok(("secret", dados))
    }

    /// What is waiting for an answer in the window.
    pub(super) fn asked(&self) -> Option<String> {
        let slot = self.lock_approval().ok()?;
        let asked = slot.as_ref().filter(|asked| !asked.granted)?;
        Some(asked.label.clone())
    }

    pub(super) fn answer_approval(&self, allow: bool) {
        let Ok(mut slot) = self.lock_approval() else {
            return;
        };
        match slot.as_mut() {
            Some(asked) if allow => {
                asked.granted = true;
                asked.since = Instant::now();
            }
            _ => *slot = None,
        }
    }

    /// Discards the expired request before returning.
    fn lock_approval(&self) -> Result<std::sync::MutexGuard<'_, Option<Approval>>> {
        let mut slot = self
            .approval
            .lock()
            .map_err(|_| anyhow!("Confirmation state became inconsistent"))?;
        if slot.as_ref().is_some_and(Approval::expired) {
            *slot = None;
        }
        Ok(slot)
    }
}

const WAITING: Answer = ("waiting_confirmation", Value::Null);
