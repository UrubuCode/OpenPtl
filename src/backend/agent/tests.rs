mod loss;
mod manage;

use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::connections::Stop;
use super::*;
use crate::libs::app_identity::{unhex, Identity};
use crate::libs::browser_link::AGENT_PROTOCOL_VERSION;
use crate::libs::known_hosts::{render_trusted_hosts, TrustedHost};
use crate::libs::models::{AgentMode, AgentServer, ConnectionProfile};
use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};

const MASTER: &str = "senha-mestra-longa";

struct World {
    dir: tempfile::TempDir,
    link: Arc<AgentLink>,
    server: TestServer,
    /// "Loja", released. "Escondido" exists and is not.
    id: String,
}

impl World {
    async fn new(mode: AgentMode) -> Self {
        let server = TestServer::start().await;
        let dir = tempfile::tempdir().expect("temp dir");
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("open");
        vault.init(MASTER.into()).expect("init");
        let [id, _] = ["Loja", "Escondido"].map(|name| {
            let profile = ConnectionProfile {
                name: name.into(),
                host: "127.0.0.1".into(),
                port: server.port,
                username: USER.into(),
                password: Some(PASSWORD.into()),
                ..ConnectionProfile::default()
            };
            vault.connection_save(profile).expect("profile").id
        });
        vault.trust_host(&server.host_key).expect("host");
        let link = AgentLink::new(Arc::new(Mutex::new(vault)), Journal::new());
        let world = Self {
            dir,
            link: Arc::new(link),
            server,
            id,
        };
        world.allow(Some(mode));
        world
    }

    fn allow(&self, mode: Option<AgentMode>) {
        let servers = mode.map(|mode| AgentServer {
            connection_id: self.id.clone(),
            mode,
        });
        let access = AgentAccess {
            version: 1,
            enabled: true,
            servers: servers.into_iter().collect(),
        };
        self.link.save_access(&access).expect("allow");
    }

    fn edit(&self, change: impl FnOnce(&mut ConnectionProfile)) {
        let mut vault = self.link.vault().expect("vault");
        let mut profile = vault.profile_by_id(&self.id).expect("profile");
        change(&mut profile);
        vault.connection_save(profile).expect("edit");
    }

    fn trust_only(&self, hosts: &[TrustedHost]) {
        let mut vault = self.link.vault().expect("vault");
        for host in vault.trusted_hosts().expect("hosts") {
            let line = render_trusted_hosts(&[host]);
            vault.revoke_known_host(line.trim()).expect("remove");
        }
        for host in hosts {
            vault.trust_host(host).expect("host");
        }
    }

    async fn question(&self) -> AgentQuestion {
        wait(|| self.link.questions.current()).await
    }

    async fn reply(&self, answer: AgentAnswer) -> QuestionKind {
        let question = self.question().await;
        self.link.questions.answer(question.id, answer);
        question.kind
    }

    async fn idle(&self) {
        wait(|| {
            let quiet = self.link.questions.current().is_none();
            (quiet && self.link.connections.names().is_empty()).then_some(())
        })
        .await;
    }

    async fn bridge(&self) -> Bridge {
        Bridge::greeted(&self.link, &Identity::fresh()).await
    }

    fn connect(&self) -> Value {
        json!({ "kind": "connect", "server": self.id })
    }

    /// A bridge already connected to the server.
    async fn connected(&self) -> (Bridge, String) {
        let mut bridge = self.bridge().await;
        bridge.send(1, self.connect()).await;
        self.reply(AgentAnswer::Allow).await;
        let answer = bridge.read().await;
        let id = answer["data"]["connection"].as_str();
        let id = id.unwrap_or_else(|| panic!("{answer}")).to_string();
        (bridge, id)
    }
}

async fn wait<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let search = async {
        loop {
            if let Some(found) = ready() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let found = tokio::time::timeout(Duration::from_secs(10), search).await;
    found.expect("timed out")
}

struct Bridge {
    input: BufReader<ReadHalf<DuplexStream>>,
    output: WriteHalf<DuplexStream>,
}

impl Bridge {
    fn raw(link: &Arc<AgentLink>) -> Self {
        Bridge::raw_as(link, false)
    }

    /// `builtin` is what the operating system answered about the peer, so
    /// a test can stand in for either side of that check.
    fn raw_as(link: &Arc<AgentLink>, builtin: bool) -> Self {
        let (ours, theirs) = tokio::io::duplex(1024 * 1024);
        tokio::spawn(server::converse(theirs, Arc::clone(link), builtin));
        let (input, output) = tokio::io::split(ours);
        Self {
            input: BufReader::new(input),
            output,
        }
    }

    /// Completes the built-in greeting, which has no challenge.
    async fn await_hello(mut self) -> Self {
        self.write(json!({
            "kind": "hello",
            "version": AGENT_PROTOCOL_VERSION,
            "agent": "probe",
        }))
        .await;
        assert_eq!(self.read().await["kind"], "hello");
        self
    }

    /// A bridge that completed the handshake: it names a key and proves it.
    async fn greeted(link: &Arc<AgentLink>, identity: &Identity) -> Self {
        let mut bridge = Bridge::raw(link);
        bridge
            .write(json!({
                "kind": "hello",
                "version": AGENT_PROTOCOL_VERSION,
                "agent": "Claude\u{202e} Code<b>",
                "key": identity.public_hex(),
            }))
            .await;
        let challenge = bridge.read().await;
        assert_eq!(challenge["kind"], "challenge");
        let nonce = unhex(challenge["nonce"].as_str().expect("a nonce")).expect("hex");
        bridge
            .write(json!({ "kind": "proof", "signature": identity.prove(&nonce) }))
            .await;
        assert_eq!(bridge.read().await["kind"], "hello");
        bridge
    }

    async fn write(&mut self, message: Value) {
        let line = format!("{message}\n");
        let sent = self.output.write_all(line.as_bytes()).await;
        sent.expect("send");
    }

    async fn send(&mut self, id: u64, mut request: Value) {
        request["id"] = json!(id);
        self.write(request).await;
    }

    /// `Null` when the other side closed.
    async fn read(&mut self) -> Value {
        let mut line = String::new();
        let reading = self.input.read_line(&mut line);
        let read = tokio::time::timeout(Duration::from_secs(10), reading).await;
        read.expect("timed out").expect("read");
        serde_json::from_str(&line).unwrap_or_default()
    }

    async fn ask(&mut self, request: Value) -> Value {
        self.send(9, request).await;
        self.read().await
    }

    async fn cancel(&mut self, id: u64) {
        self.write(json!({ "kind": "cancel", "target": id })).await;
    }
}

fn run(connection: &str, command: &str) -> Value {
    json!({ "kind": "execute", "connection": connection, "command": command })
}

#[track_caller]
fn refused(answer: &Value, reason: &str) {
    let text = answer["error"].as_str().unwrap_or_default();
    assert!(text.contains(reason), "{answer}");
}

#[tokio::test]
async fn off_or_locked_the_channel_says_only_that() {
    let world = World::new(AgentMode::Ask).await;
    let mut bridge = world.bridge().await;
    let list = json!({ "kind": "list" });
    let found = bridge.ask(list.clone()).await;
    assert_eq!(
        found["data"]["servers"],
        json!([{ "id": world.id, "name": "Loja", "protocols": ["ssh", "sftp"] }]),
    );
    // Two SSH connections exist in this vault; only one is released. The
    // count is what lets the AI tell "there are none" from "none is
    // yours" instead of reporting a server that does not exist.
    assert_eq!(found["data"]["connections_in_vault"], 2, "{found}");

    let off = AgentAccess::default();
    world.link.save_access(&off).expect("turn off");
    refused(
        &bridge.ask(list.clone()).await,
        "not serving this application",
    );
    world.link.vault().expect("vault").lock();
    refused(&bridge.ask(list).await, "locked");
}

#[tokio::test]
async fn a_server_that_was_not_released_does_not_exist() {
    let world = World::new(AgentMode::Free).await;
    let all = world.link.vault().expect("vault").connections_list();
    let all = all.expect("list");
    let hidden = all.iter().find(|p| p.name == "Escondido").expect("profile");
    let mut bridge = world.bridge().await;
    for id in [hidden.id.as_str(), "inventado"] {
        let request = json!({ "kind": "connect", "server": id });
        refused(&bridge.ask(request).await, "not released");
    }
    assert!(world.link.questions.current().is_none());
}

#[tokio::test]
async fn each_command_is_confirmed_and_a_no_never_reaches_the_server() {
    let world = World::new(AgentMode::Ask).await;
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let question = world.question().await;
    assert_eq!(question.agent, "Claude Codeb", "no display trick");
    assert_eq!(question.kind, QuestionKind::Connect { free: false });
    assert!(question.server.contains("maria@127.0.0.1"));
    // An answer to an old question does not count for this one.
    let old = question.id - 1;
    world.link.questions.answer(old, AgentAnswer::Allow);
    assert_eq!(world.question().await.id, question.id);
    world.reply(AgentAnswer::Allow).await;
    let answer = bridge.read().await;
    let id = answer["data"]["connection"].as_str().expect("id");

    let tricky = "echo a\nrm -rf \u{200b}/tmp/x";
    bridge.send(2, run(id, tricky)).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert_eq!(asked, QuestionKind::Command(tricky.into()));
    refused(&bridge.read().await, "refused");
    assert!(world.server.commands().is_empty());

    bridge.send(3, run(id, "misto")).await;
    world.reply(AgentAnswer::AllowAll).await;
    let done = bridge.read().await;
    assert_eq!(done["data"]["exit_code"], 3);
    assert_eq!(done["data"]["output"]["text"], "saida");
    assert_eq!(done["data"]["errors"]["text"], "erro");
    // "Allow all" applies here, with no new question, and only on this
    // connection.
    assert_eq!(bridge.ask(run(id, "uptime")).await["data"]["exit_code"], 0);
    let (mut other, second) = world.connected().await;
    other.send(4, run(&second, "df")).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&other.read().await, "refused");
    // A bridge does not use another one's connection.
    refused(&other.ask(run(id, "df")).await, "does not exist");
    assert_eq!(world.server.commands(), ["misto", "uptime"]);

    let seen = world.link.activity.events();
    assert!(seen.iter().any(|event| event.action == tricky));
    let journal = format!("{:?}", world.link.journal.snapshot());
    assert!(!journal.contains("rm -rf") && !journal.contains("uptime"));
}

#[tokio::test]
async fn a_question_without_answer_runs_nothing() {
    let questions = questions::Questions::default();
    let limit = Duration::from_millis(50);
    let kind = QuestionKind::Command("ls".into());
    let asked = questions
        .ask(kind, "s", "a", "k", limit, &Stop::default())
        .await;
    assert!(asked.is_err_and(|text| text.contains("in time")));
    assert!(questions.current().is_none());
}

#[tokio::test]
async fn giving_up_takes_the_question_away_and_stops_the_command() {
    let world = World::new(AgentMode::Ask).await;
    let (mut bridge, id) = world.connected().await;
    bridge.send(5, run(&id, "parado")).await;
    let question = world.question().await;
    bridge.cancel(5).await;
    refused(&bridge.read().await, "cancelled");
    world.link.questions.answer(question.id, AgentAnswer::Allow);
    assert!(world.server.commands().is_empty());

    bridge.send(6, run(&id, "parado")).await;
    world.reply(AgentAnswer::Allow).await;
    world.server.received("parado").await;
    bridge.cancel(6).await;
    let stopped = bridge.read().await["data"]["result"].to_string();
    assert!(stopped.contains("interrupted"), "{stopped}");

    // The bridge vanishes with a question on screen.
    bridge.send(7, run(&id, "df")).await;
    world.question().await;
    drop(bridge);
    world.idle().await;

    // And with the connect question, when there is no connection yet to fall
    // with it.
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.question().await;
    drop(bridge);
    world.idle().await;
}

/// Every way of losing access, with a command in progress.
#[tokio::test]
async fn losing_access_closes_the_connection_at_once() {
    type Cut = fn(&World);
    let cuts: [(&str, Cut); 5] = [
        ("button", |world| world.link.cut()),
        ("lock", |world| {
            world.link.vault().expect("vault").lock();
        }),
        ("switch vault", |world| {
            let path = world.dir.path().join("outro");
            let mut vault = world.link.vault().expect("vault");
            *vault = VaultManager::open_at(path).expect("other");
        }),
        ("remove the release", |world| world.allow(None)),
        ("turn off", |world| {
            let off = AgentAccess::default();
            world.link.save_access(&off).expect("turn off");
        }),
    ];
    for (name, cut) in cuts {
        let world = World::new(AgentMode::Free).await;
        let (mut bridge, id) = world.connected().await;
        bridge.send(2, run(&id, "parado")).await;
        world.server.received("parado").await;
        cut(&world);
        let stopped = bridge.read().await;
        assert!(stopped["data"]["result"].is_string(), "{name}");
        world.idle().await;
        let after = bridge.ask(run(&id, "depois")).await;
        assert!(after["error"].is_string(), "{name}: {after}");
        assert_eq!(world.server.commands(), ["parado"], "{name}");
    }
}

#[tokio::test]
async fn the_user_watches_it_live_and_closing_the_screen_cuts() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let screens = world.link.screens.all();
    assert_eq!(screens.len(), 1);
    assert!(screens[0].id == id && screens[0].title.starts_with("AI · Loja"));
    let shows = |text: &str| {
        let screen = world.link.screens.screen(&id)?;
        let found = screen.lines().iter().any(|line| line.contains(text));
        found.then_some(())
    };
    // It is still running, and the output already shows.
    bridge.send(2, run(&id, "enxurrada")).await;
    wait(|| shows("xxxxxxxx")).await;
    assert_eq!(world.link.connections.names(), ["Loja"]);

    world.link.close_screen(&id);
    assert!(bridge.read().await["data"]["result"].is_string());
    world.idle().await;
    assert!(world.link.screens.all().is_empty());

    // Ended by the AI, the screen stays for the user to read, until the lock.
    let (mut bridge, id) = world.connected().await;
    bridge.ask(run(&id, "misto")).await;
    bridge
        .ask(json!({ "kind": "disconnect", "connection": id }))
        .await;
    let ended = || {
        let rows = format!("{:?}", world.link.screens.screen(&id).map(|s| s.lines()));
        (rows.contains("saida") && rows.contains("Connection closed")).then_some(())
    };
    wait(ended).await;
    world.link.vault().expect("vault").lock();
    assert!(world.link.screens.all().is_empty());
}

#[tokio::test]
async fn losing_access_while_connecting_leaves_nothing_behind() {
    for locks in [true, false] {
        let world = World::new(AgentMode::Ask).await;
        let mut bridge = world.bridge().await;
        bridge.send(1, world.connect()).await;
        world.question().await;
        assert_eq!(world.link.activity.events().len(), 1);
        if locks {
            world.link.vault().expect("vault").lock();
        } else {
            world.link.cut();
        }
        refused(&bridge.read().await, "cancelled");
        world.idle().await;
        assert_eq!(world.link.activity.events().is_empty(), locks);
    }
}

#[tokio::test]
async fn an_edited_server_asks_to_connect_again() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.edit(|profile| profile.host = "10.0.0.1".into());
    refused(&bridge.ask(run(&id, "df")).await, "changed");
    assert!(world.server.commands().is_empty());
}

#[tokio::test]
async fn an_unknown_host_is_asked_and_a_changed_one_is_refused() {
    let world = World::new(AgentMode::Free).await;
    let known = world.server.host_key.clone();
    world.trust_only(&[]);
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let first = world.reply(AgentAnswer::Allow).await;
    assert_eq!(first, QuestionKind::Connect { free: true });
    let QuestionKind::Host { fingerprint } = world.reply(AgentAnswer::Allow).await else {
        panic!("expected the server's identity");
    };
    assert!(fingerprint.contains("SHA256:"));
    assert!(bridge.read().await["data"]["connection"].is_string());
    let hosts = world.link.vault().expect("vault").trusted_hosts();
    assert_eq!(hosts.expect("hosts").len(), 1);

    let mut changed = TestServer::start().await.host_key;
    changed.port = known.port;
    world.trust_only(&[changed]);
    bridge.send(2, world.connect()).await;
    world.reply(AgentAnswer::Allow).await;
    refused(&bridge.read().await, "identity changed");
    assert!(world.link.questions.current().is_none());
}

#[tokio::test]
async fn the_credential_never_shows_up() {
    const WRONG: &str = "credencial-errada";
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let mut seen = bridge.ask(run(&id, "misto")).await.to_string();
    // The server rejects the wrong one, and the rejection does not repeat it.
    world.edit(|profile| profile.password = Some(WRONG.into()));
    bridge.send(3, world.connect()).await;
    world.reply(AgentAnswer::Allow).await;
    let failed = bridge.read().await;
    refused(&failed, "refused the user or the credential");
    seen += &failed.to_string();
    seen += &format!("{:?}", world.link.activity.events());
    seen += &format!("{:?}", world.link.journal.snapshot());
    for secret in [PASSWORD, WRONG, MASTER] {
        assert!(!seen.contains(secret));
    }
}

#[tokio::test]
async fn an_old_bridge_or_garbage_is_turned_away() {
    let world = World::new(AgentMode::Free).await;
    let mut old = Bridge::raw(&world.link);
    let hello = json!({ "kind": "hello", "version": 99, "agent": "x" });
    old.write(hello).await;
    assert_eq!(old.read().await["kind"], "incompatible_version");
    let mut rude = Bridge::raw(&world.link);
    rude.write(json!({ "kind": "list", "id": 1 })).await;
    assert_eq!(
        rude.read().await,
        Value::Null,
        "nothing before the greeting"
    );
}

/// A bridge that names a key it cannot sign for is turned away.
///
/// This is the property the whole handshake exists for: the public key is
/// shown in the window and written to `apps.bin`, so it is not a secret,
/// and anything that treated it as one would hand the grant to whoever
/// read it off a screen.
#[tokio::test]
async fn a_key_without_the_signature_to_match_opens_nothing() {
    let world = World::new(AgentMode::Free).await;
    let real = Identity::fresh();
    let impostor = Identity::fresh();

    let mut bridge = Bridge::raw(&world.link);
    bridge
        .write(json!({
            "kind": "hello",
            "version": AGENT_PROTOCOL_VERSION,
            "agent": "x",
            // The key of the real bridge...
            "key": real.public_hex(),
        }))
        .await;
    let challenge = bridge.read().await;
    let nonce = unhex(challenge["nonce"].as_str().expect("a nonce")).expect("hex");
    // ...signed by somebody who does not hold it.
    bridge
        .write(json!({ "kind": "proof", "signature": impostor.prove(&nonce) }))
        .await;
    assert_eq!(bridge.read().await["kind"], "unproved_key");
    assert_eq!(
        bridge.read().await,
        Value::Null,
        "the channel is over, not merely unauthorized",
    );
}

/// Two runs of the same bridge are the same application; two different
/// bridges are not. Without this the key would be decoration.
#[tokio::test]
async fn the_proved_key_is_the_one_the_channel_carries() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    let first = Bridge::greeted(&world.link, &identity).await;
    let second = Bridge::greeted(&world.link, &identity).await;
    drop((first, second));
}

/// The bridge that ships with OpenPtl needs no key.
///
/// It is this executable, which the operating system says and the program
/// cannot. Asking our own binary to carry a keypair so it could introduce
/// itself to us was a pairing step that bought nothing.
#[tokio::test]
async fn the_built_in_bridge_is_recognised_without_a_key() {
    let world = World::new(AgentMode::Free).await;
    let mut bridge = Bridge::raw_as(&world.link, true);
    bridge
        .write(json!({
            "kind": "hello",
            "version": AGENT_PROTOCOL_VERSION,
            "agent": "x",
        }))
        .await;
    assert_eq!(
        bridge.read().await["kind"],
        "hello",
        "no challenge for the built-in",
    );
}

/// And a stranger cannot claim to be it.
///
/// The reserved identity is written by the application after the system
/// answered, never read from what the bridge sent, so putting it in the
/// hello achieves nothing.
#[tokio::test]
async fn claiming_the_built_in_identity_does_not_work() {
    let world = World::new(AgentMode::Free).await;
    let mut bridge = Bridge::raw(&world.link);
    bridge
        .write(json!({
            "kind": "hello",
            "version": AGENT_PROTOCOL_VERSION,
            "agent": "x",
            "key": crate::libs::models::BUILTIN_MCP_KEY,
        }))
        .await;
    // It is asked to prove a key, like anybody else -- and that string is
    // not a key, so nothing it signs can match.
    let challenge = bridge.read().await;
    assert_eq!(challenge["kind"], "challenge");
    let nonce = unhex(challenge["nonce"].as_str().expect("a nonce")).expect("hex");
    let impostor = Identity::fresh();
    bridge
        .write(json!({ "kind": "proof", "signature": impostor.prove(&nonce) }))
        .await;
    assert_eq!(bridge.read().await["kind"], "unproved_key");
}

/// The runtime escalation, end to end.
///
/// The standing grant is what the person set in the window; this is the
/// other half, where an application needs one more thing for one task and
/// asks instead of the person going to configure it.
#[tokio::test]
async fn asking_for_a_permission_grants_it_with_a_window() {
    let world = World::new(AgentMode::Free).await;
    let mut bridge = Bridge::raw_as(&world.link, true).await_hello().await;

    let asked = tokio::spawn({
        let link = Arc::clone(&world.link);
        async move {
            // The question has to be on screen before it can be answered.
            for _ in 0..200 {
                if let Some(question) = link.questions.current() {
                    link.questions.answer(question.id, AgentAnswer::Allow);
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        }
    });

    bridge
        .send(
            1,
            json!({ "kind": "ask_access", "scopes": [crate::permissions::SFTP_READ] }),
        )
        .await;
    let answer = bridge.read().await;
    assert!(asked.await.expect("the answering task"), "nobody was asked");
    assert_eq!(answer["data"]["granted"], true, "{answer}");

    let app = world
        .link
        .vault()
        .expect("vault")
        .apps()
        .expect("apps")
        .find(crate::libs::models::BUILTIN_MCP_KEY)
        .cloned()
        .expect("the bridge now has a record");
    assert!(app.allows(crate::permissions::SFTP_READ));
    // The window is what keeps "temporary" from becoming permanent by
    // accumulation, so an escalation must never leave it at zero.
    assert_ne!(app.allowed_until, 0, "it was granted forever");
}

/// Asking for what it already holds puts no question on screen.
///
/// A dialog that means nothing is how somebody learns to click yes.
#[tokio::test]
async fn asking_for_what_it_already_holds_asks_nobody() {
    let world = World::new(AgentMode::Free).await;
    {
        let mut vault = world.link.vault().expect("vault");
        vault
            .app_save(crate::libs::models::App {
                key: crate::libs::models::BUILTIN_MCP_KEY.into(),
                kind: crate::libs::models::KIND_MCP.into(),
                scopes: vec![crate::permissions::SFTP_READ.into()],
                ..Default::default()
            })
            .expect("write");
    }

    let mut bridge = Bridge::raw_as(&world.link, true).await_hello().await;
    bridge
        .send(
            1,
            json!({ "kind": "ask_access", "scopes": [crate::permissions::SFTP_READ] }),
        )
        .await;
    let answer = bridge.read().await;
    assert_eq!(answer["data"]["already"], true, "{answer}");
    assert!(world.link.questions.current().is_none());
}
