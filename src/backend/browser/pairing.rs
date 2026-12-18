//! Pareamento: a extensão mostra um código e o usuário o digita no aplicativo.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use rand::{rngs::OsRng, RngCore};

use super::BrowserLink;
use crate::libs::browser_channel::{commitment, pairing_code, public_bytes, PublicBytes};

/// Tempo para digitar o código.
const PENDING_LIMIT: Duration = Duration::from_secs(5 * 60);
/// Erros de digitação tolerados. Com seis algarismos, três chances ainda
/// deixam um impostor com 3 em um milhão.
const MAX_ATTEMPTS: u32 = 3;
const MAX_BROWSER_NAME: usize = 40;

/// Aguardando o usuário.
pub(super) struct Pending {
    key: PublicBytes,
    browser: String,
    code: String,
    attempts: u32,
    /// Código certo com o cofre trancado: falta a senha mestre, pela extensão.
    confirmed: bool,
    since: Instant,
}

/// Entre o compromisso da extensão e a revelação da chave dela.
pub(super) struct Offer {
    commitment: [u8; 32],
    challenge: [u8; 32],
    browser: String,
}

impl Offer {
    pub(super) fn new(commitment: [u8; 32], browser: &str) -> Self {
        let mut challenge = [0u8; 32];
        OsRng.fill_bytes(&mut challenge);
        // Vem de fora e vai para a tela: só o que é inofensivo.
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
    /// A extensão revelou a chave. Se bate com o compromisso, passa a esperar
    /// o código. Um pedido novo substitui o anterior.
    pub(super) fn reveal(&self, offer: Offer, key: PublicBytes, salt: &[u8; 32]) -> Result<()> {
        if commitment(&key, salt) != offer.commitment {
            return Err(anyhow!("compromisso_invalido"));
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
            .ok_or_else(|| anyhow!("O pedido expirou. Pareie de novo pela extensão."))?;
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        if digits != pending.code {
            pending.attempts += 1;
            if pending.attempts >= MAX_ATTEMPTS {
                *slot = None;
                return Err(anyhow!("Código errado. Pareie de novo pela extensão."));
            }
            return Err(anyhow!("O código não é o que a extensão mostra."));
        }
        if !self.is_open() {
            // Só passa a poder pedir a senha. A lista de autorizadas fica no
            // cofre, e entrar nela exige abri-lo por esta extensão.
            self.known.remember(&pending.key)?;
            pending.confirmed = true;
            pending.since = Instant::now();
            return Ok(());
        }
        self.vault()?.browser_pair(&pending.key, &pending.browser)?;
        self.known.remember(&pending.key)?;
        self.journal
            .info(format!("Extensão pareada: {}", pending.browser));
        *slot = None;
        Ok(())
    }

    /// A extensão `key` acabou de abrir o cofre: conclui a conexão confirmada
    /// enquanto ele estava trancado.
    pub(super) fn finish_pairing(&self, key: &PublicBytes) -> Result<()> {
        let mut slot = self.lock_pending()?;
        let Some(done) = slot.take_if(|item| item.confirmed && item.key == *key) else {
            return Ok(());
        };
        drop(slot);
        self.vault()?.browser_pair(&done.key, &done.browser)?;
        self.journal
            .info(format!("Extensão pareada: {}", done.browser));
        Ok(())
    }

    /// Descarta o pedido vencido antes de devolver.
    fn lock_pending(&self) -> Result<std::sync::MutexGuard<'_, Option<Pending>>> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| anyhow!("Estado do pareamento ficou inconsistente"))?;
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
