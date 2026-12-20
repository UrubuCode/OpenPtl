//! Pedidos da extensão sobre os logins. Só chega aqui extensão pareada, com o
//! cofre aberto.

use std::sync::atomic::Ordering;

use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use super::BrowserLink;
use crate::libs::browser_channel::PublicBytes;
use crate::libs::models::{SecretString, SiteLogin, SiteUri};
use crate::libs::site_match;
use crate::libs::totp::Totp;
use crate::libs::vault::{replace_sites, sites_are_exact};

pub(super) type Answer = (&'static str, Value);

/// O formulário da extensão. `item` vazio é login novo.
#[derive(Deserialize)]
pub(super) struct Draft {
    #[serde(default)]
    item: String,
    title: String,
    username: String,
    password: SecretString,
    /// Absent keeps the key the vault holds; empty removes it.
    #[serde(default)]
    totp: Option<SecretString>,
    notes: SecretString,
    sites: Vec<String>,
    exact: bool,
}

impl BrowserLink {
    pub(super) fn list(&self, origin: &str) -> Result<Answer> {
        let found: Vec<Value> = self
            .vault()?
            .site_logins_list()?
            .iter()
            .filter(|login| allowed(&login.uris, origin))
            .map(|login| {
                json!({
                    "id": login.id,
                    "title": login.title,
                    "username": login.username,
                    "has_code": login.has_totp,
                })
            })
            .collect();
        Ok(("logins", json!(found)))
    }

    /// O cofre inteiro, para a busca: nomes, usuários e endereços. A senha de
    /// cada um continua atrás da comparação de origem ou da confirmação.
    pub(super) fn list_all(&self) -> Result<Answer> {
        let logins = self.vault()?.site_logins_list()?;
        let all: Vec<Value> = logins
            .iter()
            .map(|login| {
                let sites: Vec<&str> = login.uris.iter().map(|item| item.uri.as_str()).collect();
                json!({
                    "id": login.id,
                    "title": login.title,
                    "username": login.username,
                    "has_code": login.has_totp,
                    "favorite": login.favorite,
                    "sites": sites,
                })
            })
            .collect();
        Ok(("logins", json!(all)))
    }

    /// O que foi digitado no site já está no cofre? A resposta nunca traz a
    /// senha guardada, nem diz por que não é igual.
    pub(super) fn compare(
        &self,
        origin: &str,
        username: &str,
        password: &SecretString,
    ) -> Result<Answer> {
        let vault = self.vault()?;
        let here: Vec<_> = vault
            .site_logins_list()?
            .into_iter()
            .filter(|login| allowed(&login.uris, origin))
            .collect();
        let same_user = |name: &str| name.trim().eq_ignore_ascii_case(username.trim());
        // Só senha na tela: com um login só para o site, é dele.
        let alone = username.trim().is_empty() && here.len() == 1;
        let known = here
            .iter()
            .filter(|login| alone || same_user(&login.username));

        let mut changed = None;
        for login in known {
            if vault.site_login(&login.id)?.password == *password {
                return Ok(("compared", json!({ "result": "same" })));
            }
            changed.get_or_insert(login);
        }
        let dados = match changed {
            Some(login) => {
                json!({ "result": "changed", "item": login.id, "title": login.title })
            }
            None => json!({ "result": "new" }),
        };
        Ok(("compared", dados))
    }

    pub(super) fn update_password(
        &self,
        origin: &str,
        id: &str,
        password: SecretString,
    ) -> Result<Answer> {
        let Some(mut login) = self.login_for(origin, id)? else {
            return Ok(NOT_FOUND);
        };
        if password.is_empty() || password.expose().len() > MAX_FIELD {
            return Err(anyhow!("senha_invalida"));
        }
        login.password = password;
        self.vault()?.site_login_save(login)?;
        self.changed("Senha atualizada pela extensão");
        Ok(("saved", json!({ "item": id })))
    }

    pub(super) fn set_favorite(&self, id: &str, favorite: bool) -> Result<Answer> {
        let mut vault = self.vault()?;
        let Ok(mut login) = vault.site_login(id) else {
            return Ok(NOT_FOUND);
        };
        login.favorite = favorite;
        vault.site_login_save(login)?;
        drop(vault);
        self.changed("Favorito mudado pela extensão");
        Ok(("saved", json!({ "item": id })))
    }

    /// Compara a origem de novo: ter aparecido na lista não autoriza a senha.
    fn login_for(&self, origin: &str, id: &str) -> Result<Option<SiteLogin>> {
        let found = self.vault()?.site_login(id).ok();
        Ok(found.filter(|login| allowed(&login.uris, origin)))
    }

    /// Hands over a stored password for the page that is open.
    ///
    /// `origin` comes from the request, so it proves nothing about the
    /// client — only about which login is being asked for. Past a handful of
    /// distinct logins in a few minutes this stops being form filling and
    /// starts being a sweep, and the next one is confirmed in the window.
    pub(super) fn secret(&self, key: &PublicBytes, origin: &str, id: &str) -> Result<Answer> {
        let Some(login) = self.login_for(origin, id)? else {
            return Ok(NOT_FOUND);
        };
        if self.burst.over_limit(id) {
            return self.reveal_any(key, id);
        }
        self.delivered(origin);
        let dados = json!({ "username": login.username, "password": login.password.expose() });
        Ok(("secret", dados))
    }

    pub(super) fn code(&self, origin: &str, id: &str) -> Result<Answer> {
        let Some(login) = self.login_for(origin, id)? else {
            return Ok(NOT_FOUND);
        };
        if login.totp.is_empty() {
            return Ok(NOT_FOUND);
        }
        self.idle.touch();
        Ok(("code", self.code_of(&login)?))
    }

    pub(super) fn code_of(&self, login: &SiteLogin) -> Result<Value> {
        let now = u64::try_from(chrono::Utc::now().timestamp())?;
        let code = Totp::parse(login.totp.expose())?.at(now)?;
        Ok(json!({
            "code": code.text,
            "seconds_left": code.remaining,
            "period": code.period,
        }))
    }

    pub(super) fn history(&self, origin: &str, id: &str) -> Result<Answer> {
        if self.login_for(origin, id)?.is_none() {
            return Ok(NOT_FOUND);
        }
        let passwords = self.vault()?.site_login_history(id)?;
        self.delivered(origin);
        let list: Vec<Value> = passwords
            .iter()
            .map(|item| json!({ "password": item.password.expose(), "until": item.changed_at }))
            .collect();
        Ok(("history", json!(list)))
    }

    /// Tudo o que o formulário de edição mostra.
    pub(super) fn editable(&self, origin: &str, id: &str) -> Result<Answer> {
        let Some(login) = self.login_for(origin, id)? else {
            return Ok(NOT_FOUND);
        };
        self.delivered(origin);
        let sites: Vec<&str> = login.uris.iter().map(|item| item.uri.as_str()).collect();
        let dados = json!({
            "item": login.id,
            "title": login.title,
            "username": login.username,
            "password": login.password.expose(),
            // A chave do 2FA não sai daqui; a tela só precisa saber se há.
            "has_code": !login.totp.is_empty(),
            "notes": login.notes.expose(),
            "sites": sites,
            "exact": sites_are_exact(&login.uris),
        });
        Ok(("editable", dados))
    }

    pub(super) fn save(&self, origin: &str, draft: Draft) -> Result<Answer> {
        let mut login = if draft.item.is_empty() {
            SiteLogin::default()
        } else {
            match self.login_for(origin, &draft.item)? {
                Some(login) => login,
                None => return Ok(NOT_FOUND),
            }
        };
        login.title = draft.title;
        login.username = draft.username;
        login.password = draft.password;
        if let Some(totp) = draft.totp {
            login.totp = totp;
        }
        login.notes = draft.notes;
        replace_sites(&mut login, draft.sites, draft.exact);

        // Campo recusado é assunto do formulário, não falha do canal.
        let saved = self.vault()?.site_login_save(login);
        match saved {
            Ok(login) => {
                self.changed("Login salvo pela extensão");
                Ok(("saved", json!({ "item": login.id })))
            }
            Err(error) => Ok(("invalid", json!({ "message": error.to_string() }))),
        }
    }

    pub(super) fn delete(&self, origin: &str, id: &str) -> Result<Answer> {
        if self.login_for(origin, id)?.is_none() {
            return Ok(NOT_FOUND);
        }
        self.vault()?.site_login_delete(id)?;
        self.changed("Login excluído pela extensão");
        Ok(("deleted", Value::Null))
    }

    fn delivered(&self, origin: &str) {
        self.idle.touch();
        self.journal
            .info(format!("Login entregue ao navegador: {origin}"));
    }

    /// Avisa a janela do aplicativo que a lista dela ficou velha.
    pub(super) fn changed(&self, message: &str) {
        self.idle.touch();
        self.revision.fetch_add(1, Ordering::Relaxed);
        self.journal.info(message);
    }
}

pub(super) const NOT_FOUND: Answer = ("not_found", Value::Null);

fn allowed(uris: &[SiteUri], origin: &str) -> bool {
    uris.iter().any(|uri| site_match::matches(uri, origin))
}

/// A extensão só manda texto curto; o que passa disso é erro ou abuso.
pub(super) const MAX_FIELD: usize = 10_000;

impl Draft {
    pub(super) fn check(self) -> Result<Self> {
        let texts = [self.title.as_str(), &self.username, self.password.expose()];
        let totp = self.totp.as_ref().map_or("", SecretString::expose);
        let more = [totp, self.notes.expose()];
        let sites = self.sites.iter().map(String::as_str);
        let mut all = texts.into_iter().chain(more).chain(sites);
        let too_big = self.sites.len() > 50 || all.any(|text| text.len() > MAX_FIELD);
        drop(all);
        if too_big {
            return Err(anyhow!("formulario_grande_demais"));
        }
        Ok(self)
    }
}
