use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use super::requests::Conversation;
use super::*;
use crate::libs::browser_channel::tests::connect as connect_channel;
use crate::libs::browser_channel::{commitment, pairing_code, public_bytes, Channel, PublicBytes};
use crate::libs::browser_link::frame;
use crate::libs::models::{SiteLogin, SiteMatch, SiteUri};

pub(super) const PASSWORD: &str = "senha-mestra-longa";
const SITE: &str = "https://conta.exemplo.com";

pub(super) fn link_in(dir: &Path) -> Arc<BrowserLink> {
    let mut vault = VaultManager::open_at(dir.join("cofre")).expect("abrir");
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
    // Teste nunca toca o chaveiro do sistema.
    let _ = link.identity.set(new_key());
    Arc::new(link)
}

/// Uma extensão de mentira, com a mesma sequência da verdadeira.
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

    /// Pede o pareamento e devolve o código que mostraria.
    pub(super) fn ask_to_pair(&mut self) -> String {
        let key = public_bytes(&self.key);
        let salt = [9u8; 32];
        let commit = STANDARD.encode(commitment(&key, &salt));
        let offer =
            self.send(json!({ "tipo": "parear", "compromisso": commit, "navegador": "Firefox" }));
        let app = bytes(&offer["dados"]["chave"]);
        let challenge = bytes(&offer["dados"]["desafio"]);
        let revealed = self.send(
            json!({ "tipo": "revelar", "chave": STANDARD.encode(key), "sal": STANDARD.encode(salt) }),
        );
        assert_eq!(revealed["dados"]["estado"], "aguardando");
        pairing_code(&key, &salt, &app, &challenge)
    }

    pub(super) fn greet(&mut self, app: &PublicBytes) {
        let once = new_key();
        let hello = self.send(json!({
            "tipo": "ola",
            "chave": STANDARD.encode(public_bytes(&self.key)),
            "efemera": STANDARD.encode(public_bytes(&once)),
        }));
        let app_once = bytes(&hello["dados"]["efemera"]);
        self.channel = Some(connect_channel(&self.key, &once, app, &app_once));
    }

    pub(super) fn ask(&mut self, request: Value) -> Value {
        let channel = self.channel.as_mut().expect("canal");
        let sealed = channel.seal(request.to_string().as_bytes()).expect("selar");
        let answer = self.send(json!({ "tipo": "cifrado", "dados": STANDARD.encode(sealed) }));
        assert_eq!(answer["tipo"], "cifrado", "{answer}");
        let sealed = STANDARD
            .decode(answer["dados"].as_str().expect("texto"))
            .expect("base64");
        let channel = self.channel.as_mut().expect("canal");
        serde_json::from_slice(&channel.open(&sealed).expect("abrir")).expect("json")
    }

    pub(super) fn state(&mut self) -> String {
        let answer = self.ask(json!({ "tipo": "estado" }));
        answer["dados"]["estado"].as_str().expect("estado").into()
    }
}

fn bytes<const N: usize>(value: &Value) -> [u8; N] {
    let decoded = STANDARD.decode(value.as_str().expect("texto"));
    decoded.expect("base64").try_into().expect("tamanho")
}

pub(super) fn app_key(link: &BrowserLink) -> PublicBytes {
    public_bytes(link.identity().expect("identidade"))
}

/// Cofre aberto com uma extensão já pareada e conectada.
pub(super) fn paired() -> (tempfile::TempDir, Arc<BrowserLink>, Extension) {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    link.confirm(&code).expect("confirmar");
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
    assert_eq!(extension.state(), "aguardando");
    let early = extension.ask(json!({ "tipo": "listar", "origem": SITE }));
    assert_eq!(early["tipo"], "estado", "nada antes de confirmar");

    link.confirm(&format!("{} {}", &code[..3], &code[3..]))
        .expect("código com espaço vale");
    assert_eq!(extension.state(), "pronto");
    let logins = extension.ask(json!({ "tipo": "listar", "origem": SITE }));
    assert_eq!(logins["dados"].as_array().expect("lista").len(), 1);
    assert!(!logins.to_string().contains("senha-de-teste"));

    let id = &logins["dados"][0]["id"];
    let secret = extension.ask(json!({ "tipo": "segredo", "origem": SITE, "item": id }));
    assert_eq!(secret["dados"]["senha"], "senha-de-teste-123");
    let elsewhere =
        extension.ask(json!({ "tipo": "segredo", "origem": "https://outro.org", "item": id }));
    assert_eq!(elsewhere["tipo"], "nao_encontrado");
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
    assert!(link.confirm(&code).is_err(), "o pedido já caiu");
    extension.greet(&app_key(&link));
    assert_eq!(extension.state(), "nao_pareado");
}

#[test]
fn a_key_that_does_not_match_the_commitment_is_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    let mut extension = Extension::new(&link);
    let commit = STANDARD.encode([1u8; 32]);
    extension.send(json!({ "tipo": "parear", "compromisso": commit, "navegador": "x" }));
    let key = STANDARD.encode(public_bytes(&extension.key));
    let salt = STANDARD.encode([2u8; 32]);
    let revealed = extension.send(json!({ "tipo": "revelar", "chave": key, "sal": salt }));
    assert_eq!(revealed["tipo"], "erro");
    assert!(link.pending_code().is_none());
}

#[test]
fn a_locked_vault_opens_with_the_password_and_nothing_else_leaks() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("cofre").lock();
    let answer = extension.ask(json!({ "tipo": "listar", "origem": SITE }));
    assert_eq!(
        answer["dados"],
        json!({ "estado": "trancado", "ledger": false })
    );

    let wrong = extension.ask(json!({ "tipo": "destrancar", "senha": "errada" }));
    assert_eq!(wrong["tipo"], "senha_errada");
    assert_eq!(wrong["dados"]["restantes"], 4);
    let opened = extension.ask(json!({ "tipo": "destrancar", "senha": PASSWORD }));
    assert_eq!(opened["dados"]["estado"], "pronto");
    assert!(link.is_open());
    assert_eq!(*link.failures.lock().expect("contagem"), 0);
}

fn draft(item: &str, title: &str, site: &str, totp: &str) -> Value {
    json!({
        "item": item, "titulo": title, "usuario": "maria", "senha": "nova-senha",
        "totp": totp, "notas": "", "enderecos": [site], "exato": false,
    })
}

#[test]
fn the_extension_creates_edits_and_deletes_only_for_the_open_site() {
    let (_dir, link, mut extension) = paired();
    let key = "GEZDGNBVGY3TQOJQ";
    let saved = extension.ask(json!({
        "tipo": "salvar", "origem": SITE, "login": draft("", "Novo", "exemplo.com", key)
    }));
    assert_eq!(saved["tipo"], "salvo", "{saved}");
    let id = saved["dados"]["item"].as_str().expect("id").to_string();
    assert_eq!(link.revision.load(Ordering::Relaxed), 1);

    let code = extension.ask(json!({ "tipo": "codigo", "origem": SITE, "item": id }));
    assert_eq!(code["dados"]["codigo"].as_str().map(str::len), Some(6));
    let form = extension.ask(json!({ "tipo": "editar", "origem": SITE, "item": id }));
    assert_eq!(form["dados"]["tem_codigo"], true);
    assert!(!form.to_string().contains(key), "a chave não sai do app");
    assert_eq!(form["dados"]["enderecos"], json!(["https://exemplo.com"]));

    let other = "https://outro.org";
    for tipo in ["editar", "codigo", "excluir"] {
        let refused = extension.ask(json!({ "tipo": tipo, "origem": other, "item": id }));
        assert_eq!(refused["tipo"], "nao_encontrado", "{tipo}");
    }
    let refused = extension.ask(json!({
        "tipo": "salvar", "origem": other, "login": draft(&id, "Roubado", "outro.org", "")
    }));
    assert_eq!(refused["tipo"], "nao_encontrado");

    let invalid = extension.ask(json!({
        "tipo": "salvar", "origem": SITE, "login": draft(&id, "Novo", "exemplo.com", "0189")
    }));
    assert_eq!(invalid["tipo"], "invalido");
    let mut keep = draft(&id, "Editado", "exemplo.com", "");
    keep.as_object_mut().expect("objeto").remove("totp");
    let edited = extension.ask(json!({ "tipo": "salvar", "origem": SITE, "login": keep }));
    assert_eq!(edited["dados"]["item"], json!(id));
    let kept = link.vault().expect("cofre").site_login(&id).expect("login");
    assert_eq!(kept.totp.expose(), key, "sem mandar a chave, ela fica");
    let cleared = draft(&id, "Editado", "exemplo.com", "");
    extension.ask(json!({ "tipo": "salvar", "origem": SITE, "login": cleared }));
    let kept = link.vault().expect("cofre").site_login(&id).expect("login");
    assert!(kept.totp.is_empty(), "vazia remove");
    let gone = extension.ask(json!({ "tipo": "excluir", "origem": SITE, "item": id }));
    assert_eq!(gone["tipo"], "excluido");
    let logins = extension.ask(json!({ "tipo": "listar", "origem": SITE }));
    assert_eq!(logins["dados"].as_array().expect("lista").len(), 1);
}

#[test]
fn the_extension_can_lock_the_vault() {
    let (_dir, link, mut extension) = paired();
    let answer = extension.ask(json!({ "tipo": "trancar" }));
    assert_eq!(answer["dados"]["estado"], "trancado");
    assert!(!link.is_open());
}

#[test]
fn a_typed_login_is_compared_without_revealing_the_saved_one() {
    let (_dir, link, mut extension) = paired();
    let mut compare = |site: &str, user: &str, password: &str| {
        let answer = extension.ask(json!({
            "tipo": "conferir", "origem": site, "usuario": user, "senha": password
        }));
        assert!(!answer.to_string().contains("senha-de-teste"));
        answer["dados"].clone()
    };
    let saved = "senha-de-teste-123";
    assert_eq!(compare(SITE, "Usuario.Teste ", saved)["resultado"], "igual");
    assert_eq!(compare(SITE, "", saved)["resultado"], "igual");
    assert_eq!(compare(SITE, "outra", "x")["resultado"], "novo");
    assert_eq!(compare("https://novo.net", "", "x")["resultado"], "novo");
    let changed = compare(SITE, "usuario.teste", "trocada");
    assert_eq!(
        (&changed["resultado"], &changed["titulo"]),
        (&json!("mudou"), &json!("Exemplo"))
    );

    let id = changed["item"].as_str().expect("id");
    let mut update = |site: &str| {
        extension.ask(json!({
            "tipo": "atualizar_senha", "origem": site, "item": id, "senha": "trocada"
        }))["tipo"]
            .clone()
    };
    assert_eq!(update("https://outro.org"), "nao_encontrado");
    assert_eq!(update(SITE), "salvo");
    let vault = link.vault().expect("cofre");
    assert_eq!(
        vault.site_login(id).expect("login").password.expose(),
        "trocada"
    );
    let old = vault.site_login_history(id).expect("historico");
    assert_eq!(old[0].password.expose(), saved, "a anterior fica guardada");
}

#[test]
fn another_site_needs_a_yes_in_the_window() {
    let (_dir, link, mut extension) = paired();
    let all = extension.ask(json!({ "tipo": "listar_tudo" }));
    assert_eq!(all["dados"].as_array().expect("lista").len(), 3);
    assert!(!all.to_string().contains("senha-de-teste"));
    let find = |title: &str| {
        let list = all["dados"].as_array().expect("lista").iter();
        let found = list.clone().find(|login| login["titulo"] == title);
        found.expect("login")["id"].clone()
    };
    let (wanted, other) = (find("Outro"), find("Local"));
    let mut ask = |id: &Value| extension.ask(json!({ "tipo": "revelar_outro", "item": id }));

    assert_eq!(ask(&wanted)["tipo"], "aguardando_confirmacao");
    assert_eq!(link.asked().as_deref(), Some("Outro (usuario.teste)"));
    assert_eq!(
        ask(&other)["tipo"],
        "ocupado",
        "não troca o que está na tela"
    );
    link.answer_approval(false);
    assert_eq!(
        ask(&wanted)["tipo"],
        "aguardando_confirmacao",
        "pergunta de novo"
    );
    link.answer_approval(true);
    assert_eq!(ask(&wanted)["dados"]["senha"], "senha-de-teste-123");
    assert!(link.asked().is_none());
    assert_eq!(
        ask(&other)["tipo"],
        "aguardando_confirmacao",
        "o sim vale para um"
    );
}

#[test]
fn an_unknown_program_cannot_try_to_unlock() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("cofre").lock();
    let mut stranger = Extension::new(&link);
    stranger.greet(&app_key(&link));
    for request in [
        json!({ "tipo": "estado" }),
        json!({ "tipo": "destrancar", "senha": "errada" }),
        json!({ "tipo": "destrancar", "senha": PASSWORD }),
        json!({ "tipo": "destrancar_ledger" }),
    ] {
        let answer = stranger.ask(request);
        // Nem se há Ledger ele fica sabendo.
        assert_eq!(answer["dados"], json!({ "estado": "trancado" }));
    }
    assert!(!link.is_open());
    assert_eq!(*link.failures.lock().expect("contagem"), 0);
    extension.ask(json!({ "tipo": "destrancar", "senha": PASSWORD }));
    assert!(link.is_open(), "a pareada continua podendo");
}

#[test]
fn guessing_stops_after_five_mistakes() {
    let (_dir, link, mut extension) = paired();
    link.vault().expect("cofre").lock();
    for _ in 0..5 {
        extension.ask(json!({ "tipo": "destrancar", "senha": "errada" }));
    }
    let right = extension.ask(json!({ "tipo": "destrancar", "senha": PASSWORD }));
    assert_eq!(right["tipo"], "tentativas_esgotadas");
    assert!(!link.is_open());

    link.reset_failures();
    extension.ask(json!({ "tipo": "destrancar", "senha": PASSWORD }));
    assert!(link.is_open(), "abrir no aplicativo libera de novo");
}

#[test]
fn a_revoked_or_unknown_extension_gets_nothing() {
    let (_dir, link, mut extension) = paired();
    let key = public_bytes(&extension.key);
    link.vault()
        .expect("cofre")
        .browser_unpair(&key)
        .expect("revogar");
    assert_eq!(extension.state(), "nao_pareado");

    let mut stranger = Extension::new(&link);
    stranger.greet(&app_key(&link));
    let answer = stranger.ask(json!({ "tipo": "listar", "origem": SITE }));
    assert_eq!(answer["dados"]["estado"], "nao_pareado");
}

#[test]
fn secrets_never_travel_in_the_clear() {
    let (_dir, link, mut extension) = paired();
    for tipo in ["listar", "segredo", "destrancar"] {
        let answer = extension.send(json!({
            "tipo": tipo, "origem": SITE, "item": "x", "senha": PASSWORD
        }));
        assert_eq!(answer["tipo"], "erro", "{tipo}");
    }
    let mut other = Conversation::new(Arc::clone(&link));
    assert_eq!(other.answer(b"{")["tipo"], "erro");
    let sealed = other.answer(br#"{"v":1,"id":"a","tipo":"cifrado","dados":"AAAA"}"#);
    assert_eq!(sealed["tipo"], "erro", "cifrado antes do cumprimento");
}

/// Pelo canal de verdade: um cliente que manda lixo não derruba o servidor.
#[tokio::test]
async fn the_channel_answers_and_survives_garbage() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = channel_path(dir.path());
    let server = tokio::spawn(server::serve(path.clone(), link_in(dir.path())));

    let mut garbage = connect(&path).await;
    garbage
        .write_all(&u32::MAX.to_ne_bytes())
        .await
        .expect("lixo");
    for _ in 0..2 {
        let mut client = connect(&path).await;
        let body = frame(br#"{"v":1,"id":"a","tipo":"estado"}"#).expect("quadro");
        client.write_all(&body).await.expect("pedido");
        let answer = server::read_request(&mut client).await.expect("resposta");
        let answer: Value = serde_json::from_slice(&answer).expect("json");
        assert_eq!(answer["dados"]["estado"], "nao_pareado");
    }
    assert!(!server.is_finished());
    server.abort();
}

/// Servidor para testar a extensão num navegador de verdade, com um cofre
/// descartável. `OPENPTL_E2E_DIR` é a pasta; arquivos nela dão as ordens:
/// `codigo` confirma o pareamento, `trancar` tranca e `parar` encerra.
#[tokio::test]
#[ignore = "apoio ao teste da extensão em navegador"]
async fn e2e_server() {
    let dir = PathBuf::from(std::env::var("OPENPTL_E2E_DIR").expect("OPENPTL_E2E_DIR"));
    let root = dir.join("OpenPtl");
    std::fs::create_dir_all(&root).expect("pasta");
    let link = link_in(&root);
    let server = tokio::spawn(server::serve(channel_path(&root), Arc::clone(&link)));
    std::fs::write(dir.join("pronto"), "").expect("pronto");
    while !dir.join("parar").exists() {
        assert!(!server.is_finished(), "o canal caiu");
        if let Ok(code) = std::fs::read_to_string(dir.join("codigo")) {
            let outcome = link
                .confirm(&code)
                .map_or_else(|e| e.to_string(), |()| "ok".into());
            std::fs::write(dir.join("confirmado"), outcome).expect("resposta");
            let _ = std::fs::remove_file(dir.join("codigo"));
        }
        if std::fs::remove_file(dir.join("permitir")).is_ok() {
            link.answer_approval(true);
        }
        if std::fs::remove_file(dir.join("verificar")).is_ok() {
            link.presence_verify(&PASSWORD.into());
        }
        if std::fs::remove_file(dir.join("trancar")).is_ok() {
            link.vault().expect("cofre").lock();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server.abort();
}

#[cfg(windows)]
type Client = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type Client = tokio::net::UnixStream;

async fn connect(path: &Path) -> Client {
    for _ in 0..200 {
        #[cfg(windows)]
        let client = tokio::net::windows::named_pipe::ClientOptions::new().open(path);
        #[cfg(unix)]
        let client = tokio::net::UnixStream::connect(path).await;
        if let Ok(client) = client {
            return client;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("o canal não abriu");
}
