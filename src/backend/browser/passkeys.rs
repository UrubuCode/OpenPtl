//! Passkey requests.
//!
//! The user's click happens on the page, in the extension's box. When the site
//! requires verifying the person, that is not enough: the master password is
//! asked for in the application window, and only then does the answer claim
//! that verification took place.

use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};

use super::items::{Answer, MAX_FIELD, NOT_FOUND};
use super::BrowserLink;
use crate::libs::browser_channel::PublicBytes;
use crate::libs::models::{Passkey, SecretString};
use crate::libs::passkey::{self, relying_party};
use crate::libs::vault::VaultManager;

/// Time to type the password in the window.
const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);
const WAITING: Answer = ("waiting_verification", Value::Null);
/// The page may not ask for this domain: the browser is the one that answers.
const NOT_OURS: Answer = ("passkey_unavailable", Value::Null);

#[derive(Deserialize)]
pub(super) struct NewPasskey {
    origin: String,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    site_name: String,
    account: String,
    username: String,
    #[serde(default)]
    display_name: String,
    challenge: String,
    /// Passkeys the site already knows for this account.
    #[serde(default)]
    excluded: Vec<String>,
    verify: bool,
}

#[derive(Deserialize)]
pub(super) struct UsePasskey {
    origin: String,
    #[serde(default)]
    domain: Option<String>,
    item: String,
    challenge: String,
    verify: bool,
}

#[derive(PartialEq, Eq)]
enum Progress {
    Asking,
    Verified,
    Refused,
}

/// Verification in progress. It only holds for the challenge that asked for it.
pub(super) struct Presence {
    key: PublicBytes,
    challenge: String,
    label: String,
    error: String,
    progress: Progress,
    since: Instant,
}

impl BrowserLink {
    /// The keys that serve this site. An empty `allowed` means "any".
    pub(super) fn passkeys_for(
        &self,
        origin: &str,
        wanted: Option<&str>,
        allowed: &[String],
    ) -> Result<Answer> {
        let Some(rp_id) = relying_party(origin, wanted) else {
            return Ok(NOT_OURS);
        };
        let mut found = Vec::new();
        for item in self.vault()?.passkeys()? {
            let known = allowed.is_empty() || allowed.contains(&passkey::credential_id(&item)?);
            if item.rp_id == rp_id && known {
                found.push(json!({ "id": item.id, "username": label(&item) }));
            }
        }
        Ok(("passkeys", json!({ "domain": rp_id, "passkeys": found })))
    }

    pub(super) fn passkey_create(&self, key: &PublicBytes, asked: &NewPasskey) -> Result<Answer> {
        let Some(rp_id) = relying_party(&asked.origin, asked.domain.as_deref()) else {
            return Ok(NOT_OURS);
        };
        let account = URL_SAFE_NO_PAD.decode(&asked.account)?;
        let texts = [&asked.site_name, &asked.username, &asked.display_name];
        if account.is_empty()
            || account.len() > 64
            || texts.iter().any(|text| text.len() > MAX_FIELD)
        {
            return Err(anyhow!("invalid_account"));
        }
        for item in self.vault()?.passkeys()? {
            let excluded = asked.excluded.contains(&passkey::credential_id(&item)?);
            if item.rp_id == rp_id && excluded {
                return Ok(("passkey_exists", Value::Null));
            }
        }
        let who = crate::lang::tr_args("Create a passkey at {} ({})", &[&rp_id, &asked.username]);
        if let Some(pending) = self.verify(key, asked.verify, &asked.challenge, who)? {
            return Ok(pending);
        }

        let fresh = Passkey {
            rp_name: asked.site_name.clone(),
            user_handle: asked.account.clone(),
            username: asked.username.clone(),
            display_name: asked.display_name.clone(),
            ..passkey::generate(rp_id)
        };
        // Build before storing: a malformed request leaves no orphan key.
        let made = passkey::attest(&fresh, &asked.origin, &asked.challenge, asked.verify)?;
        let saved = self.vault()?.passkey_add(fresh)?;
        self.changed(&format!("Passkey created at {}", saved.rp_id));
        let dados = json!({
            "id": passkey::credential_id(&saved)?,
            "client_data": encode(made.client_data.as_bytes()),
            "attestation": encode(&made.object),
            "authenticator_data": encode(&made.auth_data),
            "public_key": encode(&made.public_key),
            "algorithm": passkey::ALGORITHM,
        });
        Ok(("passkey_created", dados))
    }

    pub(super) fn passkey_use(&self, key: &PublicBytes, asked: &UsePasskey) -> Result<Answer> {
        let Some(rp_id) = relying_party(&asked.origin, asked.domain.as_deref()) else {
            return Ok(NOT_OURS);
        };
        let known = self.vault()?.passkeys()?;
        let Some(item) = known
            .into_iter()
            .find(|item| item.id == asked.item && item.rp_id == rp_id)
        else {
            return Ok(NOT_FOUND);
        };
        let who = crate::lang::tr_args("Sign in to {} ({})", &[&rp_id, &label(&item)]);
        if let Some(pending) = self.verify(key, asked.verify, &asked.challenge, who)? {
            return Ok(pending);
        }
        let signed = passkey::assert(&item, &asked.origin, &asked.challenge, asked.verify)?;
        self.idle.touch();
        self.journal.info(format!("Passkey used at {}", item.rp_id));
        let dados = json!({
            "id": passkey::credential_id(&item)?,
            "account": item.user_handle,
            "client_data": encode(signed.client_data.as_bytes()),
            "authenticator_data": encode(&signed.auth_data),
            "signature": encode(&signed.signature),
        });
        Ok(("passkey_used", dados))
    }

    /// `None` lets it through. Each verification serves once, and only the same challenge.
    fn verify(
        &self,
        key: &PublicBytes,
        required: bool,
        challenge: &str,
        label: String,
    ) -> Result<Option<Answer>> {
        if !required {
            return Ok(None);
        }
        let mut slot = self.lock_presence()?;
        match slot.as_ref() {
            Some(asked) if asked.key == *key && asked.challenge == challenge => {
                let answer = match asked.progress {
                    Progress::Asking => return Ok(Some(WAITING)),
                    Progress::Verified => None,
                    Progress::Refused => Some(("verification_refused", Value::Null)),
                };
                *slot = None;
                Ok(answer)
            }
            // One request at a time: another one does not replace what is on screen.
            Some(asked) if asked.progress == Progress::Asking => Ok(Some(("busy", Value::Null))),
            _ => {
                *slot = Some(Presence {
                    key: *key,
                    challenge: challenge.to_string(),
                    label,
                    error: String::new(),
                    progress: Progress::Asking,
                    since: Instant::now(),
                });
                Ok(Some(WAITING))
            }
        }
    }

    /// What the window shows: the request and the error of the last attempt.
    pub(super) fn presence_asked(&self) -> Option<(String, String)> {
        let slot = self.lock_presence().ok()?;
        let asked = slot
            .as_ref()
            .filter(|asked| asked.progress == Progress::Asking)?;
        Some((asked.label.clone(), asked.error.clone()))
    }

    /// Checks the master password. It is slow (Argon2id): do not call it from
    /// the interface. The vault is not held in the meantime.
    pub(super) fn presence_verify(&self, password: &SecretString) {
        let header = self
            .vault()
            .and_then(|vault| Ok((vault.vault_id(), vault.remote_header()?)));
        let matches = header.and_then(|(id, header)| {
            VaultManager::password_matches_header(&id, &header, password.expose())
        });
        let Ok(mut slot) = self.lock_presence() else {
            return;
        };
        let Some(asked) = slot.as_mut() else {
            return;
        };
        match matches {
            Ok(true) => asked.progress = Progress::Verified,
            Ok(false) => asked.error = crate::lang::tr("Incorrect master password."),
            Err(error) => asked.error = error.to_string(),
        }
    }

    pub(super) fn presence_refuse(&self) {
        if let Ok(mut slot) = self.lock_presence() {
            if let Some(asked) = slot.as_mut() {
                asked.progress = Progress::Refused;
            }
        }
    }

    /// Discards the expired request before returning.
    fn lock_presence(&self) -> Result<MutexGuard<'_, Option<Presence>>> {
        let mut slot = self
            .presence
            .lock()
            .map_err(|_| anyhow!("Verification state became inconsistent"))?;
        if slot
            .as_ref()
            .is_some_and(|asked| asked.since.elapsed() > ASK_LIMIT)
        {
            *slot = None;
        }
        Ok(slot)
    }
}

fn label(item: &Passkey) -> String {
    let names = [&item.username, &item.display_name, &item.rp_name];
    let found = names.into_iter().find(|name| !name.trim().is_empty());
    found.unwrap_or(&item.rp_id).clone()
}

fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}
