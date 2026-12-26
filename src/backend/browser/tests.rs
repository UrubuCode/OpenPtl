use serde_json::{json, Value};

use super::requests::Conversation;
use super::*;
use crate::libs::browser_channel::tests::connect as connect_channel;
use crate::libs::browser_channel::{commitment, pairing_code, public_bytes, Channel, PublicBytes};
use crate::libs::models::{SiteLogin, SiteMatch, SiteUri};

pub(super) const PASSWORD: &str = "senha-mestra-longa";
const SITE: &str = "https://conta.exemplo.com";

pub(super) fn link_in(dir: &Path) -> Arc<BrowserLink> {
    let mut vault = VaultManager::open_at(dir.join("cofre")).expect("open");
    vault.init(PASSWORD.to_string()).expect("init");
    for (title, site) in [
        ("Exemplo", "exemplo.com"),
        ("Outro", "outro.org"),
        ("Local", "http://127.0.0.1:8765"),
    ] {
        let login = SiteLogin {
            title: title.into(),
            username: "usuario.teste".into(),
            password: "senha-de-teste-123".into(),
            uris: vec![SiteUri {
                uri: site.into(),
                matching: SiteMatch::BaseDomain,
            }],
            ..SiteLogin::default()
        };
        vault.site_login_save(login).expect("login");
    }
    let link = BrowserLink::new(
        Arc::new(Mutex::new(vault)),
        Arc::new(IdleClock::new()),
        Journal::new(),
        dir,
    );
    // Tests never touch the system keychain.
    let _ = link.identity.set(new_key());
    Arc::new(link)
}

/// A fake extension, with the same sequence as the real one.
pub(super) struct Extension {
    key: SecretKey,
    talk: Conversation,
    channel: Option<Channel>,
}

impl Extension {
    pub(super) fn new(link: &Arc<BrowserLink>) -> Self {
        Self {
            key: new_key(),
            talk: Conversation::new(Arc::clone(link)),
            channel: None,
        }
    }

    fn send(&mut self, mut message: Value) -> Value {
        message["v"] = json!(1);
        message["id"] = json!("a");
        self.talk.answer(message.to_string().as_bytes())
    }

    /// Asks for pairing and returns the code it would show.
    pub(super) fn ask_to_pair(&mut self) -> String {
        let key = public_bytes(&self.key);
        let salt = [9u8; 32];
        let commit = STANDARD.encode(commitment(&key, &salt));
        let offer =
            self.send(json!({ "kind": "pair", "commitment": commit, "browser": "Firefox" }));
        let app = bytes(&offer["data"]["key"]);
        let challenge = bytes(&offer["data"]["challenge"]);
        let revealed = self.send(
            json!({ "kind": "reveal", "key": STANDARD.encode(key), "salt": STANDARD.encode(salt) }),
        );
        assert_eq!(revealed["data"]["state"], "waiting");
        pairing_code(&key, &salt, &app, &challenge)
    }

    pub(super) fn greet(&mut self, app: &PublicBytes) {
        let once = new_key();
        let hello = self.send(json!({
            "kind": "hello",
            "key": STANDARD.encode(public_bytes(&self.key)),
            "ephemeral": STANDARD.encode(public_bytes(&once)),
        }));
        let app_once = bytes(&hello["data"]["ephemeral"]);
        self.channel = Some(connect_channel(&self.key, &once, app, &app_once));
    }

    pub(super) fn ask(&mut self, request: Value) -> Value {
        let channel = self.channel.as_mut().expect("channel");
        let sealed = channel.seal(request.to_string().as_bytes()).expect("seal");
        let answer = self.send(json!({ "kind": "sealed", "data": STANDARD.encode(sealed) }));
        assert_eq!(answer["kind"], "sealed", "{answer}");
        let sealed = STANDARD
            .decode(answer["data"].as_str().expect("text"))
            .expect("base64");
        let channel = self.channel.as_mut().expect("channel");
        serde_json::from_slice(&channel.open(&sealed).expect("open")).expect("json")
    }

    pub(super) fn state(&mut self) -> String {
        let answer = self.ask(json!({ "kind": "state" }));
        answer["data"]["state"].as_str().expect("state").into()
    }
}

fn bytes<const N: usize>(value: &Value) -> [u8; N] {
    let decoded = STANDARD.decode(value.as_str().expect("text"));
    decoded.expect("base64").try_into().expect("size")
}

pub(super) fn app_key(link: &BrowserLink) -> PublicBytes {
    public_bytes(link.identity().expect("identity"))
}

/// Open vault with an extension already paired and connected.
pub(super) fn paired() -> (tempfile::TempDir, Arc<BrowserLink>, Extension) {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    link.confirm(&code).expect("confirm");
    extension.greet(&app_key(&link));
    (dir, link, extension)
}

#[test]
fn typing_the_code_pairs_and_then_the_logins_appear() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    assert_eq!(link.pending_browser().as_deref(), Some("Firefox"));
    extension.greet(&app_key(&link));
    assert_eq!(extension.state(), "waiting");
    let early = extension.ask(json!({ "kind": "list", "origin": SITE }));
    assert_eq!(early["kind"], "state", "nothing before confirming");

    link.confirm(&format!("{} {}", &code[..3], &code[3..]))
        .expect("a code with a space counts");
    assert_eq!(extension.state(), "ready");
    let logins = extension.ask(json!({ "kind": "list", "origin": SITE }));
    assert_eq!(logins["data"].as_array().expect("list").len(), 1);
    assert!(!logins.to_string().contains("senha-de-teste"));

    let id = &logins["data"][0]["id"];
    let secret = extension.ask(json!({ "kind": "secret", "origin": SITE, "item": id }));
    assert_eq!(secret["data"]["password"], "senha-de-teste-123");
    let elsewhere =
        extension.ask(json!({ "kind": "secret", "origin": "https://outro.org", "item": id }));
    assert_eq!(elsewhere["kind"], "not_found");
}

#[test]
fn a_wrong_code_never_pairs_and_the_request_is_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..3 {
        assert!(link.confirm(wrong).is_err());
    }
    assert!(
        link.confirm(&code).is_err(),
        "the request has already lapsed"
    );
    extension.greet(&app_key(&link));
    assert_eq!(extension.state(), "not_paired");
}

#[test]
fn a_key_that_does_not_match_the_commitment_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let commit = STANDARD.encode([1u8; 32]);
    extension.send(json!({ "kind": "pair", "commitment": commit, "browser": "x" }));
    let key = STANDARD.encode(public_bytes(&extension.key));
    let salt = STANDARD.encode([2u8; 32]);
    let revealed = extension.send(json!({ "kind": "reveal", "key": key, "salt": salt }));
    assert_eq!(revealed["kind"], "error");
    assert!(link.pending_code().is_none());
}

#[test]
fn a_locked_vault_opens_with_the_password_and_nothing_else_leaks() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("vault").lock();
    let answer = extension.ask(json!({ "kind": "list", "origin": SITE }));
    assert_eq!(
        answer["data"],
        json!({ "state": "locked", "ledger": false })
    );

    let wrong = extension.ask(json!({ "kind": "unlock", "password": "errada" }));
    assert_eq!(wrong["kind"], "wrong_password");
    assert_eq!(wrong["data"]["attempts_left"], 4);
    let opened = extension.ask(json!({ "kind": "unlock", "password": PASSWORD }));
    assert_eq!(opened["data"]["state"], "ready");
    assert!(link.is_open());
    assert_eq!(*link.failures.lock().expect("count"), 0);
}

fn draft(item: &str, title: &str, site: &str, totp: &str) -> Value {
    json!({
        "item": item, "title": title, "username": "maria", "password": "nova-senha",
        "totp": totp, "notes": "", "sites": [site], "exact": false,
    })
}

#[test]
fn the_extension_creates_edits_and_deletes_only_for_the_open_site() {
    let (_dir, link, mut extension) = paired();
    let key = "GEZDGNBVGY3TQOJQ";
    let saved = extension.ask(json!({
        "kind": "save", "origin": SITE, "login": draft("", "Novo", "exemplo.com", key)
    }));
    assert_eq!(saved["kind"], "saved", "{saved}");
    let id = saved["data"]["item"].as_str().expect("id").to_string();
    assert_eq!(link.revision.load(Ordering::Relaxed), 1);

    let code = extension.ask(json!({ "kind": "code", "origin": SITE, "item": id }));
    assert_eq!(code["data"]["code"].as_str().map(str::len), Some(6));
    let form = extension.ask(json!({ "kind": "edit", "origin": SITE, "item": id }));
    assert_eq!(form["data"]["has_code"], true);
    assert!(
        !form.to_string().contains(key),
        "the key does not leave the app"
    );
    assert_eq!(form["data"]["sites"], json!(["https://exemplo.com"]));

    let other = "https://outro.org";
    for kind in ["edit", "code", "delete"] {
        let refused = extension.ask(json!({ "kind": kind, "origin": other, "item": id }));
        assert_eq!(refused["kind"], "not_found", "{kind}");
    }
    let refused = extension.ask(json!({
        "kind": "save", "origin": other, "login": draft(&id, "Roubado", "outro.org", "")
    }));
    assert_eq!(refused["kind"], "not_found");

    let invalid = extension.ask(json!({
        "kind": "save", "origin": SITE, "login": draft(&id, "Novo", "exemplo.com", "0189")
    }));
    assert_eq!(invalid["kind"], "invalid");
    let mut keep = draft(&id, "Editado", "exemplo.com", "");
    keep.as_object_mut().expect("object").remove("totp");
    let edited = extension.ask(json!({ "kind": "save", "origin": SITE, "login": keep }));
    assert_eq!(edited["data"]["item"], json!(id));
    let kept = link.vault().expect("vault").site_login(&id).expect("login");
    assert_eq!(kept.totp.expose(), key, "without sending the key, it stays");
    let cleared = draft(&id, "Editado", "exemplo.com", "");
    extension.ask(json!({ "kind": "save", "origin": SITE, "login": cleared }));
    let kept = link.vault().expect("vault").site_login(&id).expect("login");
    assert!(kept.totp.is_empty(), "empty removes");
    let gone = extension.ask(json!({ "kind": "delete", "origin": SITE, "item": id }));
    assert_eq!(gone["kind"], "deleted");
    let logins = extension.ask(json!({ "kind": "list", "origin": SITE }));
    assert_eq!(logins["data"].as_array().expect("list").len(), 1);
}

#[test]
fn the_extension_can_lock_the_vault() {
    let (_dir, link, mut extension) = paired();
    let answer = extension.ask(json!({ "kind": "lock" }));
    assert_eq!(answer["data"]["state"], "locked");
    assert!(!link.is_open());
}

#[test]
fn a_typed_login_is_compared_without_revealing_the_saved_one() {
    let (_dir, link, mut extension) = paired();
    let mut compare = |site: &str, user: &str, password: &str| {
        let answer = extension.ask(json!({
            "kind": "compare", "origin": site, "username": user, "password": password
        }));
        assert!(!answer.to_string().contains("senha-de-teste"));
        answer["data"].clone()
    };
    let saved = "senha-de-teste-123";
    assert_eq!(compare(SITE, "Usuario.Teste ", saved)["result"], "same");
    assert_eq!(compare(SITE, "", saved)["result"], "same");
    assert_eq!(compare(SITE, "outra", "x")["result"], "new");
    assert_eq!(compare("https://novo.net", "", "x")["result"], "new");
    let changed = compare(SITE, "usuario.teste", "trocada");
    assert_eq!(
        (&changed["result"], &changed["title"]),
        (&json!("changed"), &json!("Exemplo"))
    );

    let id = changed["item"].as_str().expect("id");
    let mut update = |site: &str| {
        extension.ask(json!({
            "kind": "update_password", "origin": site, "item": id, "password": "trocada"
        }))["kind"]
            .clone()
    };
    assert_eq!(update("https://outro.org"), "not_found");
    assert_eq!(update(SITE), "saved");
    let vault = link.vault().expect("vault");
    assert_eq!(
        vault.site_login(id).expect("login").password.expose(),
        "trocada"
    );
    let old = vault.site_login_history(id).expect("history");
    assert_eq!(old[0].password.expose(), saved, "the previous one is kept");
}

#[test]
fn another_site_needs_a_yes_in_the_window() {
    let (_dir, link, mut extension) = paired();
    let all = extension.ask(json!({ "kind": "list_all" }));
    assert_eq!(all["data"].as_array().expect("list").len(), 3);
    assert!(!all.to_string().contains("senha-de-teste"));
    let find = |title: &str| {
        let list = all["data"].as_array().expect("list").iter();
        let found = list.clone().find(|login| login["title"] == title);
        found.expect("login")["id"].clone()
    };
    let (wanted, other) = (find("Outro"), find("Local"));
    let mut ask = |id: &Value| extension.ask(json!({ "kind": "reveal_any", "item": id }));

    assert_eq!(ask(&wanted)["kind"], "waiting_confirmation");
    assert_eq!(link.asked().as_deref(), Some("Outro (usuario.teste)"));
    assert_eq!(
        ask(&other)["kind"],
        "busy",
        "does not replace what is on screen"
    );
    link.answer_approval(false);
    assert_eq!(
        ask(&wanted)["kind"],
        "waiting_confirmation",
        "pergunta de novo"
    );
    link.answer_approval(true);
    assert_eq!(ask(&wanted)["data"]["password"], "senha-de-teste-123");
    assert!(link.asked().is_none());
    assert_eq!(
        ask(&other)["kind"],
        "waiting_confirmation",
        "o sim vale para um"
    );
}

#[test]
fn an_unknown_program_cannot_try_to_unlock() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("vault").lock();
    let mut stranger = Extension::new(&link);
    stranger.greet(&app_key(&link));
    for request in [
        json!({ "kind": "state" }),
        json!({ "kind": "unlock", "password": "errada" }),
        json!({ "kind": "unlock", "password": PASSWORD }),
        json!({ "kind": "unlock_ledger" }),
    ] {
        let answer = stranger.ask(request);
        // It does not even learn whether there is a Ledger.
        assert_eq!(answer["data"], json!({ "state": "locked" }));
    }
    assert!(!link.is_open());
    assert_eq!(*link.failures.lock().expect("count"), 0);
    extension.ask(json!({ "kind": "unlock", "password": PASSWORD }));
    assert!(link.is_open(), "the paired one can still do it");
}

#[test]
fn guessing_stops_after_five_mistakes() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("vault").lock();
    for _ in 0..5 {
        extension.ask(json!({ "kind": "unlock", "password": "errada" }));
    }
    let right = extension.ask(json!({ "kind": "unlock", "password": PASSWORD }));
    assert_eq!(right["kind"], "attempts_exhausted");
    assert!(!link.is_open());

    link.reset_failures();
    extension.ask(json!({ "kind": "unlock", "password": PASSWORD }));
    assert!(
        link.is_open(),
        "opening in the application releases it again"
    );
}

#[test]
fn a_revoked_or_unknown_extension_gets_nothing() {
    let (_dir, link, mut extension) = paired();
    let key = public_bytes(&extension.key);
    link.vault()
        .expect("vault")
        .browser_unpair(&key)
        .expect("revoke");
    assert_eq!(extension.state(), "not_paired");

    let mut stranger = Extension::new(&link);
    stranger.greet(&app_key(&link));
    let answer = stranger.ask(json!({ "kind": "list", "origin": SITE }));
    assert_eq!(answer["data"]["state"], "not_paired");
}

#[test]
fn secrets_never_travel_in_the_clear() {
    let (_dir, link, mut extension) = paired();
    for kind in ["list", "secret", "unlock"] {
        let answer = extension.send(json!({
            "kind": kind, "origin": SITE, "item": "x", "password": PASSWORD
        }));
        assert_eq!(answer["kind"], "error", "{kind}");
    }
    let mut other = Conversation::new(Arc::clone(&link));
    assert_eq!(other.answer(b"{")["kind"], "error");
    let sealed = other.answer(br#"{"v":1,"id":"a","kind":"sealed","data":"AAAA"}"#);
    assert_eq!(sealed["kind"], "error", "encrypted before the greeting");
}

/// A route call is answered by the route layer, even with the vault locked.
///
/// The ordering is the point. Every other verb on this channel is refused
/// here first, with `{"state":"locked"}` — and that answer says nothing
/// about which route was asked for, carries no status, and has no place in
/// a contract other people write clients against. A route call has to reach
/// `src/http` so that the client gets 423 and the single vocabulary.
///
/// What it cannot reach in a test is a `Backend`: one owns an instance lock
/// and a runtime, so there is none to wire here, and the hook answers
/// `not_ready`. That is still the assertion that matters — anything but
/// `{"state":"locked"}` proves the call left this file through the route
/// path, and a regression that puts the guard back in front shows up as
/// exactly that state.
#[test]
fn a_route_call_is_not_answered_by_the_locked_guard() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("vault").lock();

    let answer = extension.ask(json!({
        "kind": "call",
        "method": "GET",
        "path": "/v1/websites",
    }));

    assert_ne!(
        answer["data"]["state"], "locked",
        "the locked guard answered a route call: {answer}"
    );
    assert_eq!(answer["kind"], "call");
    assert_eq!(answer["data"]["status"], 503);
    assert_eq!(answer["data"]["body"]["error"], "not_ready");
}

/// A method the route layer does not serve is refused without reaching it.
#[test]
fn an_unknown_method_is_refused_with_its_own_status() {
    let (_dir, _link, mut extension) = paired();
    let answer = extension.ask(json!({
        "kind": "call",
        "method": "PUT",
        "path": "/v1/websites",
    }));
    assert_eq!(answer["data"]["status"], 405);
    assert_eq!(answer["data"]["body"]["error"], "unknown_method");
}

/// An enrolment code binds the channel's key to the prepared application.
///
/// The key it binds is the one the CHANNEL proved, never one from the body:
/// an extension that could name a key would enrol somebody else's, and the
/// grant the person prepared would land on a stranger.
#[test]
fn an_enrolment_code_binds_the_key_the_channel_proved() {
    let (_dir, link, mut extension) = paired();
    let code = link
        .vault()
        .expect("vault")
        .enrolment_open("Firefox", crate::libs::models::KIND_BROWSER)
        .expect("code");

    let answer = extension.ask(json!({ "kind": "enrol", "code": code }));
    assert_eq!(answer["kind"], "enrolled", "{answer}");
    assert_eq!(answer["data"]["label"], "Firefox");

    let enrolled = hex_of(&public_bytes(&extension.key));
    let apps = link.vault().expect("vault").apps().expect("apps");
    assert!(
        apps.find(&enrolled).is_some(),
        "the proved key was not the one enrolled"
    );
}

/// A code is spent once, and the second try does not cost the channel.
///
/// Both halves matter. Spent-once is what makes a code read off a
/// screenshot later worthless; answering inside the channel is what keeps
/// a typo from costing a reconnect, which an `Err` on this path does.
#[test]
fn a_code_is_spent_once_and_a_bad_one_keeps_the_channel() {
    let (_dir, link, mut extension) = paired();
    let code = link
        .vault()
        .expect("vault")
        .enrolment_open("Firefox", crate::libs::models::KIND_BROWSER)
        .expect("code");
    assert_eq!(
        extension.ask(json!({ "kind": "enrol", "code": code.clone() }))["kind"],
        "enrolled"
    );

    let again = extension.ask(json!({ "kind": "enrol", "code": code }));
    assert_eq!(again["kind"], "enrol_failed", "{again}");
    assert_eq!(again["data"]["error"], "invalid_code");

    // Still usable: the proof that the refusal did not tear it down.
    assert_eq!(
        extension.ask(json!({ "kind": "enrol", "code": "NOPE" }))["data"]["error"],
        "invalid_code"
    );
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
