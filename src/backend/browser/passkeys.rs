//! Pedidos de chave de acesso.
//!
//! O clique do usuário acontece na página, na caixa da extensão. Quando o site
//! exige verificar a pessoa, isso não basta: a senha mestre é pedida na janela
//! do aplicativo, e só então a resposta afirma que houve verificação.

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

/// Tempo para digitar a senha na janela.
const ASK_LIMIT: Duration = Duration::from_secs(2 * 60);
const WAITING: Answer = ("aguardando_verificacao", Value::Null);
/// A página não pode pedir este domínio: quem responde é o navegador.
const NOT_OURS: Answer = ("chave_indisponivel", Value::Null);

#[derive(Deserialize)]
pub(super) struct NewPasskey {
    origem: String,
    #[serde(default)]
    dominio: Option<String>,
    #[serde(default)]
    nome_do_site: String,
    conta: String,
    usuario: String,
    #[serde(default)]
    nome: String,
    desafio: String,
    /// Chaves que o site já conhece para esta conta.
    #[serde(default)]
    excluidas: Vec<String>,
    verificar: bool,
}

#[derive(Deserialize)]
pub(super) struct UsePasskey {
    origem: String,
    #[serde(default)]
    dominio: Option<String>,
    item: String,
    desafio: String,
    verificar: bool,
}

#[derive(PartialEq, Eq)]
enum Progress {
    Asking,
    Verified,
    Refused,
}

/// Verificação em andamento. Vale só para o desafio que a pediu.
pub(super) struct Presence {
    key: PublicBytes,
    challenge: String,
    label: String,
    error: String,
    progress: Progress,
    since: Instant,
}

impl BrowserLink {
    /// As chaves que servem a este site. `allowed` vazio é "qualquer uma".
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
                found.push(json!({ "id": item.id, "usuario": label(&item) }));
            }
        }
        Ok(("chaves", json!({ "dominio": rp_id, "chaves": found })))
    }

    pub(super) fn passkey_create(&self, key: &PublicBytes, asked: &NewPasskey) -> Result<Answer> {
        let Some(rp_id) = relying_party(&asked.origem, asked.dominio.as_deref()) else {
            return Ok(NOT_OURS);
        };
        let account = URL_SAFE_NO_PAD.decode(&asked.conta)?;
        let texts = [&asked.nome_do_site, &asked.usuario, &asked.nome];
        if account.is_empty()
            || account.len() > 64
            || texts.iter().any(|text| text.len() > MAX_FIELD)
        {
            return Err(anyhow!("conta_invalida"));
        }
        for item in self.vault()?.passkeys()? {
            let excluded = asked.excluidas.contains(&passkey::credential_id(&item)?);
            if item.rp_id == rp_id && excluded {
                return Ok(("chave_ja_existe", Value::Null));
            }
        }
        let who = format!("Criar chave de acesso em {rp_id} ({})", asked.usuario);
        if let Some(pending) = self.verify(key, asked.verificar, &asked.desafio, who)? {
            return Ok(pending);
        }

        let fresh = Passkey {
            rp_name: asked.nome_do_site.clone(),
            user_handle: asked.conta.clone(),
            username: asked.usuario.clone(),
            display_name: asked.nome.clone(),
            ..passkey::generate(rp_id)
        };
        // Monta antes de guardar: um pedido torto não deixa chave órfã.
        let made = passkey::attest(&fresh, &asked.origem, &asked.desafio, asked.verificar)?;
        let saved = self.vault()?.passkey_add(fresh)?;
        self.changed(&format!("Chave de acesso criada em {}", saved.rp_id));
        let dados = json!({
            "id": passkey::credential_id(&saved)?,
            "dados_do_cliente": encode(made.client_data.as_bytes()),
            "atestado": encode(&made.object),
            "autenticador": encode(&made.auth_data),
            "chave_publica": encode(&made.public_key),
            "algoritmo": passkey::ALGORITHM,
        });
        Ok(("chave_criada", dados))
    }

    pub(super) fn passkey_use(&self, key: &PublicBytes, asked: &UsePasskey) -> Result<Answer> {
        let Some(rp_id) = relying_party(&asked.origem, asked.dominio.as_deref()) else {
            return Ok(NOT_OURS);
        };
        let known = self.vault()?.passkeys()?;
        let Some(item) = known
            .into_iter()
            .find(|item| item.id == asked.item && item.rp_id == rp_id)
        else {
            return Ok(NOT_FOUND);
        };
        let who = format!("Entrar em {rp_id} ({})", label(&item));
        if let Some(pending) = self.verify(key, asked.verificar, &asked.desafio, who)? {
            return Ok(pending);
        }
        let signed = passkey::assert(&item, &asked.origem, &asked.desafio, asked.verificar)?;
        self.idle.touch();
        self.journal
            .info(format!("Chave de acesso usada em {}", item.rp_id));
        let dados = json!({
            "id": passkey::credential_id(&item)?,
            "conta": item.user_handle,
            "dados_do_cliente": encode(signed.client_data.as_bytes()),
            "autenticador": encode(&signed.auth_data),
            "assinatura": encode(&signed.signature),
        });
        Ok(("chave_usada", dados))
    }

    /// `None` libera. Cada verificação serve uma vez, e só ao mesmo desafio.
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
                    Progress::Refused => Some(("verificacao_recusada", Value::Null)),
                };
                *slot = None;
                Ok(answer)
            }
            // Um pedido por vez: outro não troca o que está na tela.
            Some(asked) if asked.progress == Progress::Asking => Ok(Some(("ocupado", Value::Null))),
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

    /// O que a janela mostra: o pedido e o erro da última tentativa.
    pub(super) fn presence_asked(&self) -> Option<(String, String)> {
        let slot = self.lock_presence().ok()?;
        let asked = slot
            .as_ref()
            .filter(|asked| asked.progress == Progress::Asking)?;
        Some((asked.label.clone(), asked.error.clone()))
    }

    /// Confere a senha mestre. Demora (Argon2id): não chame da interface. O
    /// cofre não fica preso enquanto isso.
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
            Ok(false) => asked.error = "Senha mestre incorreta.".into(),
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

    /// Descarta o pedido vencido antes de devolver.
    fn lock_presence(&self) -> Result<MutexGuard<'_, Option<Presence>>> {
        let mut slot = self
            .presence
            .lock()
            .map_err(|_| anyhow!("Estado da verificação ficou inconsistente"))?;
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
