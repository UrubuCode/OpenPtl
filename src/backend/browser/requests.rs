//! Uma conversa com a extensão: do cumprimento aos pedidos cifrados.

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use zeroize::Zeroizing;

use super::items::{Answer, Draft};
use super::pairing::Offer;
use super::passkeys::{NewPasskey, UsePasskey};
use super::BrowserLink;
use crate::libs::browser_channel::{public_bytes, Channel, PublicBytes};
use crate::libs::browser_link::{reply, PROTOCOL_VERSION};
use crate::libs::ledger;
use crate::libs::models::SecretString;

/// Senhas erradas seguidas antes de só aceitar o destravamento no aplicativo.
const MAX_FAILURES: u32 = 5;

/// O que passa em claro.
#[derive(Deserialize)]
struct Envelope {
    v: u32,
    #[serde(default)]
    id: String,
    #[serde(flatten)]
    message: Message,
}

#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
enum Message {
    Estado,
    Parear {
        compromisso: String,
        navegador: String,
    },
    Revelar {
        chave: String,
        sal: String,
    },
    Ola {
        chave: String,
        efemera: String,
    },
    Cifrado {
        dados: String,
    },
}

/// O que só passa dentro do canal.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
enum Request {
    Estado,
    Destrancar {
        senha: SecretString,
    },
    DestrancarLedger,
    Trancar,
    Listar {
        origem: String,
    },
    ListarTudo,
    RevelarOutro {
        item: String,
    },
    Favoritar {
        item: String,
        favorito: bool,
    },
    Segredo {
        origem: String,
        item: String,
    },
    Codigo {
        origem: String,
        item: String,
    },
    Historico {
        origem: String,
        item: String,
    },
    Conferir {
        origem: String,
        usuario: String,
        senha: SecretString,
    },
    AtualizarSenha {
        origem: String,
        item: String,
        senha: SecretString,
    },
    Editar {
        origem: String,
        item: String,
    },
    Salvar {
        origem: String,
        login: Draft,
    },
    Excluir {
        origem: String,
        item: String,
    },
    ListarChaves {
        origem: String,
        #[serde(default)]
        dominio: Option<String>,
        #[serde(default)]
        permitidas: Vec<String>,
    },
    CriarChave(NewPasskey),
    UsarChave(UsePasskey),
}

pub(super) struct Conversation {
    link: Arc<BrowserLink>,
    offer: Option<Offer>,
    channel: Option<(Channel, PublicBytes)>,
}

impl Conversation {
    pub(super) fn new(link: Arc<BrowserLink>) -> Self {
        Self {
            link,
            offer: None,
            channel: None,
        }
    }

    pub(super) fn answer(&mut self, body: &[u8]) -> Value {
        let Ok(envelope) = serde_json::from_slice::<Envelope>(body) else {
            return failure("", "pedido_invalido");
        };
        if envelope.v != PROTOCOL_VERSION {
            return failure(&envelope.id, "versao_incompativel");
        }
        match self.handle(envelope.message) {
            Ok((tipo, dados)) => reply(&envelope.id, tipo, dados),
            Err(error) => {
                // Quadro ruim derruba o canal: não há como continuar em dia.
                self.channel = None;
                self.link
                    .journal
                    .warning(format!("Pedido do navegador recusado: {error}"));
                failure(&envelope.id, "recusado")
            }
        }
    }

    fn handle(&mut self, message: Message) -> Result<Answer> {
        match message {
            // Quem não se identificou não sabe se há Ledger nem pareamentos.
            Message::Estado => Ok(("estado", state(self.link.plain_state()))),
            Message::Parear {
                compromisso,
                navegador,
            } => {
                let offer = Offer::new(decode(&compromisso)?, &navegador);
                let dados = json!({
                    "chave": STANDARD.encode(public_bytes(self.link.identity()?)),
                    "desafio": STANDARD.encode(offer.challenge()),
                });
                self.offer = Some(offer);
                Ok(("parear", dados))
            }
            Message::Revelar { chave, sal } => {
                let offer = self.offer.take().ok_or_else(|| anyhow!("fora_de_ordem"))?;
                self.link.reveal(offer, decode(&chave)?, &decode(&sal)?)?;
                Ok(("estado", state("aguardando")))
            }
            Message::Ola { chave, efemera } => {
                let key = decode(&chave)?;
                let (channel, once) =
                    Channel::accept(self.link.identity()?, &key, &decode(&efemera)?)?;
                self.channel = Some((channel, key));
                Ok(("ola", json!({ "efemera": STANDARD.encode(once) })))
            }
            Message::Cifrado { dados } => {
                let (channel, key) = self
                    .channel
                    .as_mut()
                    .ok_or_else(|| anyhow!("fora_de_ordem"))?;
                let plain = channel.open(&STANDARD.decode(dados)?)?;
                let request = serde_json::from_slice(&plain)?;
                let (tipo, dados) = self.link.serve_request(key, request)?;
                let body = Zeroizing::new(json!({ "tipo": tipo, "dados": dados }).to_string());
                let sealed = channel.seal(body.as_bytes())?;
                Ok(("cifrado", json!(STANDARD.encode(sealed))))
            }
        }
    }
}

impl BrowserLink {
    fn plain_state(&self) -> &'static str {
        if self.is_open() {
            "nao_pareado"
        } else {
            "trancado"
        }
    }

    /// Só chega aqui quem provou ter a chave `key`. Ter a chave não basta: ela
    /// precisa estar na lista do cofre, que só se lê aberto.
    fn serve_request(&self, key: &PublicBytes, request: Request) -> Result<Answer> {
        // Trancado, a lista do cofre não se lê: vale a do chaveiro.
        if !self.is_open() && !self.known.contains(key) {
            let waiting = self.is_pending(key);
            return Ok((
                "estado",
                state(if waiting { "aguardando" } else { "trancado" }),
            ));
        }
        match request {
            Request::Destrancar { ref senha } if !self.is_open() => {
                if let Some(refusal) = self.unlock_with_password(senha)? {
                    return Ok(refusal);
                }
                self.finish_pairing(key)?;
            }
            Request::DestrancarLedger if !self.is_open() => {
                if let Err(error) =
                    super::super::ledger::unlock(&self.vault, ledger::open_transport)
                {
                    return Ok(("ledger", json!({ "mensagem": error.to_string() })));
                }
                self.unlocked();
                self.finish_pairing(key)?;
            }
            _ => {}
        }
        if !self.is_open() {
            return Ok(("estado", self.locked_state()));
        }
        if !self.vault()?.browser_is_paired(key)? {
            let waiting = self.is_pending(key);
            return Ok((
                "estado",
                state(if waiting { "aguardando" } else { "nao_pareado" }),
            ));
        }
        self.known.remember(key)?;
        match request {
            Request::Listar { origem } => self.list(&origem),
            Request::ListarTudo => self.list_all(),
            Request::RevelarOutro { item } => self.reveal_any(key, &item),
            Request::Favoritar { item, favorito } => self.set_favorite(&item, favorito),
            Request::Segredo { origem, item } => self.secret(key, &origem, &item),
            Request::Codigo { origem, item } => self.code(&origem, &item),
            Request::Historico { origem, item } => self.history(&origem, &item),
            Request::Conferir {
                origem,
                usuario,
                senha,
            } => self.compare(&origem, &usuario, &senha),
            Request::AtualizarSenha {
                origem,
                item,
                senha,
            } => self.update_password(&origem, &item, senha),
            Request::Editar { origem, item } => self.editable(&origem, &item),
            Request::Salvar { origem, login } => self.save(&origem, login.check()?),
            Request::Excluir { origem, item } => self.delete(&origem, &item),
            Request::ListarChaves {
                origem,
                dominio,
                permitidas,
            } => self.passkeys_for(&origem, dominio.as_deref(), &permitidas),
            Request::CriarChave(asked) => self.passkey_create(key, &asked),
            Request::UsarChave(asked) => self.passkey_use(key, &asked),
            Request::Trancar => {
                self.vault()?.lock();
                self.journal.info("Cofre trancado pela extensão");
                Ok(("estado", self.locked_state()))
            }
            _ => Ok(("estado", state("pronto"))),
        }
    }

    /// `Some` é a resposta de recusa; `None`, cofre aberto.
    fn unlock_with_password(&self, password: &SecretString) -> Result<Option<Answer>> {
        let mut failures = self
            .failures
            .lock()
            .map_err(|_| anyhow!("Contagem de tentativas inconsistente"))?;
        if *failures >= MAX_FAILURES {
            return Ok(Some(("tentativas_esgotadas", Value::Null)));
        }
        let opened = self.vault()?.unlock(password.expose().to_string());
        if opened.is_err() {
            *failures += 1;
            self.journal
                .warning("Senha mestre errada digitada na extensão do navegador");
            let left = MAX_FAILURES - *failures;
            return Ok(Some(("senha_errada", json!({ "restantes": left }))));
        }
        drop(failures);
        self.unlocked();
        Ok(None)
    }

    fn unlocked(&self) {
        self.reset_failures();
        self.idle.touch();
        self.journal.info("Cofre destrancado pela extensão");
    }

    /// Abrir no aplicativo prova que o dono está presente e zera a contagem.
    pub(in crate::backend) fn reset_failures(&self) {
        if let Ok(mut failures) = self.failures.lock() {
            *failures = 0;
        }
    }

    fn locked_state(&self) -> Value {
        let has_ledger = self
            .vault()
            .and_then(|vault| vault.ledger_info())
            .is_ok_and(|info| info.is_some());
        let ledger = has_ledger && ledger::transport_available();
        json!({ "estado": "trancado", "ledger": ledger })
    }
}

fn state(name: &str) -> Value {
    json!({ "estado": name })
}

fn failure(id: &str, code: &str) -> Value {
    reply(id, "erro", json!({ "codigo": code }))
}

fn decode<const N: usize>(text: &str) -> Result<[u8; N]> {
    STANDARD
        .decode(text)?
        .try_into()
        .map_err(|_| anyhow!("tamanho_invalido"))
}
