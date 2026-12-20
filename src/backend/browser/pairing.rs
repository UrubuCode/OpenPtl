//! Pairing: the extension shows a code and the user types it into the application.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use rand::{rngs::OsRng, RngCore};

use super::BrowserLink;
use crate::libs::browser_channel::{commitment, pairing_code, public_bytes, PublicBytes};

/// Time to type the code.
const PENDING_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Typing mistakes tolerated. With six digits, three chances still leave an
/// impostor with 3 in a million.
const MAX_ATTEMPTS: u32 = 3;
const MAX_BROWSER_NAME: usize = 40;

/// Waiting for the user.
pub(super) struct Pending {
    key: PublicBytes,
    browser: String,
    code: String,
    attempts: u32,
    /// Right code with the vault locked: the master password is still missing, through the extension.
    confirmed: bool,
    since: Instant,
}

/// Between the extension's commitment and the reveal of its key.
pub(super) struct Offer {
    commitment: [u8; 32],
    challenge: [u8; 32],
    browser: String,
}

impl Offer {
    pub(super) fn new(commitment: [u8; 32], browser: &str) -> Self {
        let mut challenge = [0u8; 32];
        OsRng.fill_bytes(&mut challenge);
        // It comes from outside and goes to the screen: only what is harmless.
        let name: String = browser
            .chars()
            .filter(|c| c.is_alphanumeric() || " .-()".contains(*c))
            .take(MAX_BROWSER_NAME)
            .collect();
        let browser = match name.trim() {
            "" => "Navegador".to_string(),
            name => name.to_string(),
        };
        Self {
            commitment,
            challenge,
            browser,
        }
    }

    pub(super) fn challenge(&self) -> &[u8; 32] {
        &self.challenge
    }
}

impl BrowserLink {
    /// The extension revealed its key. If it matches the commitment, it starts
    /// waiting for the code. A new request replaces the previous one.
    pub(super) fn reveal(&self, offer: Offer, key: PublicBytes, salt: &[u8; 32]) -> Result<()> {
        if commitment(&key, salt) != offer.commitment {
            return Err(anyhow!("invalid_commitment"));
        }
        let app = public_bytes(self.identity()?);
        let pending = Pending {
            code: pairing_code(&key, salt, &app, &offer.challenge),
            key,
            browser: offer.browser,
            attempts: 0,
            confirmed: false,
            since: Instant::now(),
        };
        *self.lock_pending()? = Some(pending);
        Ok(())
    }

    pub(super) fn is_pending(&self, key: &PublicBytes) -> bool {
        self.lock_pending().is_ok_and(|pending| {
            let waiting = pending.as_ref().filter(|item| !item.confirmed);
            waiting.is_some_and(|item| item.key == *key)
        })
    }

    pub(super) fn pending_browser(&self) -> Option<String> {
        let pending = self.lock_pending().ok()?;
        let waiting = pending.as_ref().filter(|item| !item.confirmed)?;
        Some(waiting.browser.clone())
    }

    pub(super) fn refuse(&self) {
        if let Ok(mut pending) = self.lock_pending() {
            *pending = None;
        }
    }

    pub(super) fn confirm(&self, typed: &str) -> Result<()> {
        let mut slot = self.lock_pending()?;
        let pending = slot
            .as_mut()
            .ok_or_else(|| anyhow!("The request expired. Pair again through the extension."))?;
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        if digits != pending.code {
            pending.attempts += 1;
            if pending.attempts >= MAX_ATTEMPTS {
                *slot = None;
                return Err(anyhow!("Wrong code. Pair again through the extension."));
            }
            return Err(anyhow!("The code is not the one the extension shows."));
        }
        if !self.is_open() {
            // It only becomes able to ask for the password. The list of
            // authorized ones lives in the vault, and getting onto it requires
            // opening the vault through this extension.
            self.known.remember(&pending.key)?;
            pending.confirmed = true;
            pending.since = Instant::now();
            return Ok(());
        }
        self.vault()?.browser_pair(&pending.key, &pending.browser)?;
        self.known.remember(&pending.key)?;
        self.journal
            .info(format!("Extension paired: {}", pending.browser));
        *slot = None;
        Ok(())
    }

    /// The extension `key` has just opened the vault: completes the connection
    /// that was confirmed while it was locked.
    pub(super) fn finish_pairing(&self, key: &PublicBytes) -> Result<()> {
        let mut slot = self.lock_pending()?;
        let Some(done) = slot.take_if(|item| item.confirmed && item.key == *key) else {
            return Ok(());
        };
        drop(slot);
        self.vault()?.browser_pair(&done.key, &done.browser)?;
        self.journal
            .info(format!("Extension paired: {}", done.browser));
        Ok(())
    }

    /// Discards the expired request before returning.
    fn lock_pending(&self) -> Result<std::sync::MutexGuard<'_, Option<Pending>>> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| anyhow!("Pairing state became inconsistent"))?;
        if pending
            .as_ref()
            .is_some_and(|item| item.since.elapsed() > PENDING_LIMIT)
        {
            *pending = None;
        }
        Ok(pending)
    }

    #[cfg(test)]
    pub(super) fn pending_code(&self) -> Option<String> {
        let pending = self.lock_pending().ok()?;
        pending.as_ref().map(|item| item.code.clone())
    }
}
