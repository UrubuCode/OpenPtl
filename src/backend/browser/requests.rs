//! One conversation with the extension: from the greeting to the encrypted requests.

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

/// Consecutive wrong passwords before unlocking is only accepted in the application.
const MAX_FAILURES: u32 = 5;

/// What travels in the clear.
#[derive(Deserialize)]
struct Envelope {
    v: u32,
    #[serde(default)]
    id: String,
    #[serde(flatten)]
    message: Message,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Message {
    State,
    Pair { commitment: String, browser: String },
    Reveal { key: String, salt: String },
    Hello { key: String, ephemeral: String },
    Sealed { data: String },
}

/// What only travels inside the channel.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Request {
    /// A call on the route layer. The one verb that decides nothing here.
    Call(super::calls::RouteCall),
    /// Binds this channel.s key to the application the person prepared.
    Enrol {
        code: String,
    },
    State,
    Unlock {
        password: SecretString,
    },
    UnlockLedger,
    Lock,
    List {
        origin: String,
    },
    ListAll,
    RevealAny {
        item: String,
    },
    Favorite {
        item: String,
        favorite: bool,
    },
    Secret {
        origin: String,
        item: String,
    },
    Code {
        origin: String,
        item: String,
    },
    History {
        origin: String,
        item: String,
    },
    Compare {
        origin: String,
        username: String,
        password: SecretString,
    },
    UpdatePassword {
        origin: String,
        item: String,
        password: SecretString,
    },
    Edit {
        origin: String,
        item: String,
    },
    Save {
        origin: String,
        login: Draft,
    },
    Delete {
        origin: String,
        item: String,
    },
    ListPasskeys {
        origin: String,
        #[serde(default)]
        domain: Option<String>,
        #[serde(default)]
        allowed: Vec<String>,
    },
    CreatePasskey(NewPasskey),
    UsePasskey(UsePasskey),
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
            return failure("", "invalid_request");
        };
        if envelope.v != PROTOCOL_VERSION {
            return failure(&envelope.id, "incompatible_version");
        }
        match self.handle(envelope.message) {
            Ok((kind, data)) => reply(&envelope.id, kind, data),
            Err(error) => {
                // A bad frame brings the channel down: there is no way to stay in step.
                self.channel = None;
                self.link
                    .journal
                    .warning(format!("Browser request refused: {error}"));
                failure(&envelope.id, "refused")
            }
        }
    }

    fn handle(&mut self, message: Message) -> Result<Answer> {
        match message {
            // Whoever has not identified themselves learns neither about a
            // Ledger nor about the pairings.
            //
            // It does learn the application's PUBLIC key, which is how a
            // client that has not enrolled yet opens the channel at all and
            // sends its code through it. That is not a secret given away:
            // the key is public by definition, the channel is already open
            // to any program of this user, and what decides whether a key
            // is served is `apps.bin`, not knowing this one. Before, the
            // key arrived during a pairing the person started — which
            // bought a step and no security, since whoever wanted it only
            // had to start that pairing.
            Message::State => {
                let mut data = state(self.link.plain_state());
                data["key"] = json!(STANDARD.encode(public_bytes(self.link.identity()?)));
                Ok(("state", data))
            }
            Message::Pair {
                commitment,
                browser,
            } => {
                let offer = Offer::new(decode(&commitment)?, &browser);
                let data = json!({
                    "key": STANDARD.encode(public_bytes(self.link.identity()?)),
                    "challenge": STANDARD.encode(offer.challenge()),
                });
                self.offer = Some(offer);
                Ok(("pair", data))
            }
            Message::Reveal { key, salt } => {
                let offer = self.offer.take().ok_or_else(|| anyhow!("out_of_order"))?;
                self.link.reveal(offer, decode(&key)?, &decode(&salt)?)?;
                Ok(("state", state("waiting")))
            }
            Message::Hello { key, ephemeral } => {
                let peer = decode(&key)?;
                let (channel, once) =
                    Channel::accept(self.link.identity()?, &peer, &decode(&ephemeral)?)?;
                self.channel = Some((channel, peer));
                Ok(("hello", json!({ "ephemeral": STANDARD.encode(once) })))
            }
            Message::Sealed { data } => {
                let (channel, key) = self
                    .channel
                    .as_mut()
                    .ok_or_else(|| anyhow!("out_of_order"))?;
                let plain = channel.open(&STANDARD.decode(data)?)?;
                let request = serde_json::from_slice(&plain)?;
                let (kind, body) = self.link.serve_request(key, request)?;
                let answer = Zeroizing::new(json!({ "kind": kind, "data": body }).to_string());
                let sealed = channel.seal(answer.as_bytes())?;
                Ok(("sealed", json!(STANDARD.encode(sealed))))
            }
        }
    }
}

impl BrowserLink {
    fn plain_state(&self) -> &'static str {
        if self.is_open() {
            "not_paired"
        } else {
            "locked"
        }
    }

    /// Only someone who proved to hold the key `key` gets here. Holding the
    /// key is not enough: it must be on the vault's list, which can only be
    /// read while open.
    fn serve_request(&self, key: &PublicBytes, request: Request) -> Result<Answer> {
        // Before the guard below, deliberately: a route call must be
        // refused BY the route layer, which answers 423 for a locked vault
        // and 401 for a key nobody enrolled. Answering here first would
        // give the same two cases a second, different vocabulary.
        if let Request::Call(call) = request {
            return Ok(self.serve_call(key, call));
        }
        // Enrolling is how a key stops being a stranger, so it cannot be
        // behind the check that refuses strangers.
        if let Request::Enrol { ref code } = request {
            return Ok(self.enrol(key, code));
        }
        // While locked, the vault's list cannot be read: the keychain's one applies.
        if !self.is_open() && !self.known.contains(key) {
            let waiting = self.is_pending(key);
            return Ok(("state", state(if waiting { "waiting" } else { "locked" })));
        }
        match request {
            Request::Unlock {
                password: ref senha,
            } if !self.is_open() => {
                if let Some(refusal) = self.unlock_with_password(senha)? {
                    return Ok(refusal);
                }
                self.finish_pairing(key)?;
            }
            Request::UnlockLedger if !self.is_open() => {
                if let Err(error) =
                    super::super::ledger::unlock(&self.vault, ledger::open_transport)
                {
                    return Ok(("ledger", json!({ "message": error.to_string() })));
                }
                self.unlocked();
                self.finish_pairing(key)?;
            }
            _ => {}
        }
        if !self.is_open() {
            return Ok(("state", self.locked_state()));
        }
        if !self.vault()?.browser_is_paired(key)? {
            let waiting = self.is_pending(key);
            return Ok((
                "state",
                state(if waiting { "waiting" } else { "not_paired" }),
            ));
        }
        self.known.remember(key)?;
        match request {
            Request::List { origin } => self.list(&origin),
            Request::ListAll => self.list_all(),
            Request::RevealAny { item } => self.reveal_any(key, &item),
            Request::Favorite { item, favorite } => self.set_favorite(&item, favorite),
            Request::Secret { origin, item } => self.secret(key, &origin, &item),
            Request::Code { origin, item } => self.code(&origin, &item),
            Request::History { origin, item } => self.history(&origin, &item),
            Request::Compare {
                origin,
                username,
                password,
            } => self.compare(&origin, &username, &password),
            Request::UpdatePassword {
                origin,
                item,
                password,
            } => self.update_password(&origin, &item, password),
            Request::Edit { origin, item } => self.editable(&origin, &item),
            Request::Save { origin, login } => self.save(&origin, login.check()?),
            Request::Delete { origin, item } => self.delete(&origin, &item),
            Request::ListPasskeys {
                origin,
                domain,
                allowed,
            } => self.passkeys_for(&origin, domain.as_deref(), &allowed),
            Request::CreatePasskey(asked) => self.passkey_create(key, &asked),
            Request::UsePasskey(asked) => self.passkey_use(key, &asked),
            Request::Lock => {
                self.vault()?.lock();
                self.journal.info("Vault locked by the extension");
                Ok(("state", self.locked_state()))
            }
            _ => Ok(("state", state("ready"))),
        }
    }

    /// `Some` is the refusal answer; `None`, vault open.
    fn unlock_with_password(&self, password: &SecretString) -> Result<Option<Answer>> {
        let mut failures = self
            .failures
            .lock()
            .map_err(|_| anyhow!("Attempt count inconsistent"))?;
        if *failures >= MAX_FAILURES {
            return Ok(Some(("attempts_exhausted", Value::Null)));
        }
        let opened = self.vault()?.unlock(password.expose().to_string());
        if opened.is_err() {
            *failures += 1;
            self.journal
                .warning("Wrong master password typed in the browser extension");
            let left = MAX_FAILURES - *failures;
            return Ok(Some(("wrong_password", json!({ "attempts_left": left }))));
        }
        drop(failures);
        self.unlocked();
        Ok(None)
    }

    fn unlocked(&self) {
        self.reset_failures();
        self.idle.touch();
        self.journal.info("Vault unlocked by the extension");
    }

    /// Opening in the application proves the owner is present and resets the count.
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
        json!({ "state": "locked", "ledger": ledger })
    }
}

fn state(name: &str) -> Value {
    json!({ "state": name })
}

fn failure(id: &str, code: &str) -> Value {
    reply(id, "error", json!({ "code": code }))
}

fn decode<const N: usize>(text: &str) -> Result<[u8; N]> {
    STANDARD
        .decode(text)?
        .try_into()
        .map_err(|_| anyhow!("invalid_length"))
}
