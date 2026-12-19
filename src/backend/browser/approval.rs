//! Senha de um login que não é do site aberto: o usuário confirma na janela do
//! aplicativo.
//!
//! A extensão lista o cofre inteiro, para haver busca, mas só nomes e usuários.
//!
//! Esta barreira sozinha NÃO impede uma extensão comprometida de levar tudo:
//! a origem vem dentro do pedido, e a listagem já entrega os endereços de cada
//! login, então dá para pedir cada senha citando a origem do próprio item e
//! passar na verificação. Quem fecha essa porta é o limite de rajada em
//! `burst.rs`; aqui se resolve o caso do site errado.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use super::items::{Answer, NOT_FOUND};
use super::BrowserLink;
use crate::libs::browser_channel::PublicBytes;
use crate::libs::models::SiteLogin;

/// Tempo para responder na janela.
const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);
/// Depois do sim, vale para este login por pouco tempo: ir ao aplicativo fecha
/// a janela da extensão, e o usuário precisa poder voltar e copiar.
const GRANT_LIMIT: Duration = Duration::from_secs(60);

pub(super) struct Approval {
    key: PublicBytes,
    item: String,
    /// Nome e usuário do login, para o usuário reconhecer.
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
    /// Entrega se já foi permitido; senão pede, e a extensão pergunta de novo.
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
            // Um pedido por vez: outro não troca o que está na tela.
            Some(asked) if !asked.granted => Ok(("ocupado", Value::Null)),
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
            "Login entregue ao navegador com confirmação: {}",
            login.title
        ));
        let code = match login.totp.is_empty() {
            true => Value::Null,
            false => self.code_of(login)?,
        };
        let dados = json!({
            "usuario": login.username,
            "senha": login.password.expose(),
            "codigo": code,
        });
        Ok(("segredo", dados))
    }

    /// O que está esperando resposta na janela.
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

    /// Descarta o pedido vencido antes de devolver.
    fn lock_approval(&self) -> Result<std::sync::MutexGuard<'_, Option<Approval>>> {
        let mut slot = self
            .approval
            .lock()
            .map_err(|_| anyhow!("Estado da confirmação ficou inconsistente"))?;
        if slot.as_ref().is_some_and(Approval::expired) {
            *slot = None;
        }
        Ok(slot)
    }
}

const WAITING: Answer = ("aguardando_confirmacao", Value::Null);
