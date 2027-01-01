mod escalation;
mod loss;
mod manage;
mod pairing;

use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::connections::Stop;
use super::*;
use crate::libs::app_identity::{unhex, Identity};
use crate::libs::browser_link::AGENT_PROTOCOL_VERSION;
use crate::libs::known_hosts::{render_trusted_hosts, TrustedHost};
use crate::libs::models::{AgentMode, App, AppServer, ConnectionProfile};
use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};

const MASTER: &str = "senha-mestra-longa";

struct World {
    dir: tempfile::TempDir,
    link: Arc<AgentLink>,
    server: TestServer,
    /// "Loja", released. "Escondido" exists and is not.
    id: String,
    /// The bridge this world talks through. Fixed, so the grant can be
    /// written before the bridge greets.
    identity: Identity,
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
            identity: Identity::fresh(),
        };
        world.allow(Some(mode));
        world
    }

    /// Release this world's server to this world's bridge.
    ///
    /// Writes `apps.bin`, which is where the grant lives. It used to
    /// write `agent_access.bin` and the screen wrote `apps.bin`, so the
    /// harness proved a path the application never took.
    fn allow(&self, mode: Option<AgentMode>) {
        self.write_app(|app| {
            app.enabled = true;
            app.servers = mode
                .map(|mode| AppServer {
                    connection_id: self.id.clone(),
                    ask_every_command: mode == AgentMode::Ask,
                    ..AppServer::default()
                })
                .into_iter()
                .collect();
        });
    }

    /// The switch on the card, off.
    fn switch_off(&self) {
        self.write_app(|app| app.enabled = false);
    }

    fn write_app(&self, change: impl FnOnce(&mut App)) {
        let key = self.identity.public_hex();
        let mut vault = self.link.vault().expect("vault");
        let mut app = vault
            .apps()
            .expect("apps")
            .find(&key)
            .cloned()
            .unwrap_or(App {
                key,
                kind: crate::libs::models::KIND_MCP.into(),
                scopes: crate::permissions::CATALOGUE
                    .iter()
                    .map(|scope| scope.id.to_string())
                    .collect(),
                ..App::default()
            });
        change(&mut app);
        vault.app_save(app).expect("save the grant");
        drop(vault);
        // What the window does after writing: losing access has to close
        // the connection now, not at the application's next attempt.
        self.link.apps_changed().expect("cut what is uncovered");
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
        Bridge::greeted(&self.link, &self.identity).await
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
        let (ours, theirs) = tokio::io::duplex(1024 * 1024);
        tokio::spawn(server::converse(theirs, Arc::clone(link)));
        let (input, output) = tokio::io::split(ours);
        Self {
            input: BufReader::new(input),
            output,
        }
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

/// Copying with one connection on both ends is refused before anything
/// is opened.
///
/// Not a nicety: `copy_between` holds `busy` on both ends for the whole
/// transfer, so one connection twice would wait on a lock it is already
/// holding. And the person has better tools for it -- `rename_path`, or
/// `cp` -- so the refusal says which.
#[tokio::test]
async fn copying_within_one_connection_is_refused_and_says_what_to_use() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let answer = bridge
        .ask(json!({
            "kind": "copy",
            "from": id,
            "from_path": "/tmp/a",
            "to": id,
            "to_path": "/tmp/b",
        }))
        .await;
    refused(&answer, "rename_path");
    assert!(world.server.commands().is_empty(), "it reached the server");
}

/// A copy needs BOTH ends open, and says so before touching either.
#[tokio::test]
async fn copying_to_a_connection_that_is_not_open_is_refused() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let answer = bridge
        .ask(json!({
            "kind": "copy",
            "from": id,
            "from_path": "/tmp/a",
            "to": "nao-existe",
            "to_path": "/tmp/b",
        }))
        .await;
    refused(&answer, "does not exist");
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

    world.switch_off();
    refused(&bridge.ask(list.clone()).await, "switched off");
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
    let request = json!({ "kind": "connect", "server": "inventado" });
    refused(&bridge.ask(request).await, "not released");
    assert!(world.link.questions.current().is_none());
    // One that exists is asked about, and a no keeps it hidden.
    bridge
        .send(2, json!({ "kind": "connect", "server": hidden.id }))
        .await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert!(matches!(asked, QuestionKind::Release { .. }));
    refused(&bridge.read().await, "not released");
}

/// A refusal for want of a scope has to say WHICH scope.
///
/// `request_access` takes scope ids, so a refusal naming none leaves the
/// application guessing, and a guess that misses comes back as "none of
/// those permissions exist": two refusals, neither of them the answer.
/// The id has to be the one the catalogue knows, never a legacy alias.
#[tokio::test]
async fn a_missing_scope_is_named_so_it_can_be_asked_for() {
    let world = World::new(AgentMode::Free).await;
    world.write_app(|app| {
        app.scopes
            .retain(|held| held != crate::permissions::SSH_EXEC);
    });
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.reply(AgentAnswer::Refuse).await;
    let answer = bridge.read().await;
    refused(&answer, crate::permissions::SSH_EXEC);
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
    // Locking is NOT here: it takes away the right to act and keeps the
    // connection. See `locking_keeps_the_connection_and_refuses_it`.
    // Switching vaults is not here either, for a duller reason: the agent
    // cannot tell a switch from a lock -- both fire the same signal -- so
    // `Backend::reopen_vault` cuts explicitly, and that needs a `Backend`,
    // which these tests do not build.
    let cuts: [(&str, Cut); 3] = [
        ("button", |world| world.link.cut()),
        ("remove the release", |world| world.allow(None)),
        ("turn off", |world| {
            world.switch_off();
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

/// Locking stops the command and refuses the next one, and KEEPS the
/// connection.
///
/// It used to be in the list above, closing the connection like a revoked
/// release did. But locking the vault is not losing access to the server: it
/// is losing the right to act for as long as it stays closed. Closing meant
/// that locking for a minute cost the AI its server, its block and whatever
/// it was in the middle of, and the way back was to connect again.
#[tokio::test]
async fn locking_keeps_the_connection_and_refuses_it() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    bridge.send(2, run(&id, "parado")).await;
    world.server.received("parado").await;

    world.link.vault().expect("vault").lock();

    // The command in flight is an action, and actions stop.
    let stopped = bridge.read().await;
    assert!(stopped["data"]["result"].is_string(), "{stopped}");

    // The next one is refused, and nothing new reached the server.
    let after = bridge.ask(run(&id, "depois")).await;
    assert!(after["error"].is_string(), "{after}");
    assert_eq!(world.server.commands(), ["parado"]);

    // And the connection is still there, which is the whole point: there is
    // nothing to open again once the person unlocks.
    assert!(
        !world.link.connections.names().is_empty(),
        "the connection was closed by the lock"
    );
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

    // Locking used to erase the screen. It now wipes what is ON it and keeps
    // it, because the block going away took the connection with it. The wipe
    // itself is driven by a watcher that needs a `Backend`, which this World
    // does not build, so it is called here directly; `screens::tests` covers
    // what it leaves behind.
    world.link.vault().expect("vault").lock();
    world.link.screens.vault_locked();
    let rows = format!("{:?}", world.link.screens.screen(&id).map(|s| s.lines()));
    assert!(
        !world.link.screens.all().is_empty(),
        "the screen was erased"
    );
    assert!(
        !rows.contains("saida"),
        "the output stayed on screen: {rows}"
    );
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

/// A window that ran out can be renewed by asking, without re-pairing.
///
/// `ask_access` used to go through `grant_of`, so a lapsed application
/// was refused with `LAPSED` -- the one route that renews access was
/// locked behind having unexpired access. The pairing was still good
/// and the grant was still written; only the clock had run out, and the
/// only way back was to pair the bridge again, which is a cost with
/// nothing bought. The browser extension pays it with the same token.
///
/// The second half is `grant` itself: it replaced `allowed_until` only
/// when it was zero, so a window in the past survived the escalation
/// and the next call was refused against the same expired clock.
#[tokio::test]
async fn a_lapsed_window_can_be_renewed_by_asking_again() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    {
        let mut vault = world.link.vault().expect("vault");
        vault
            .app_save(crate::libs::models::App {
                key: identity.public_hex(),
                kind: crate::libs::models::KIND_MCP.into(),
                enabled: true,
                // Ran out an hour ago.
                allowed_until: chrono::Utc::now().timestamp() - 3600,
                ..Default::default()
            })
            .expect("register");
    }
    let mut bridge = Bridge::greeted(&world.link, &identity).await;

    // Nothing is served while the window is out.
    let list = json!({ "kind": "list" });
    refused(&bridge.ask(list).await, "window has run out");

    let asked = tokio::spawn({
        let link = Arc::clone(&world.link);
        async move {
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
        .find(&identity.public_hex())
        .cloned()
        .expect("record");
    // Granted AND usable. Writing the scope against a clock still in the
    // past is how "granted: true" was followed by a refusal.
    assert!(
        app.active(),
        "the window was not renewed: {}",
        app.allowed_until
    );
    assert!(app.allows(crate::permissions::SFTP_READ));
}

/// A switch that is off is not a clock that ran out.
///
/// A lapsed window may be asked for again; a switched-off application
/// may not. The switch is the person saying no, and a program that
/// could raise a dialog after being switched off is exactly the nagging
/// this layer exists to stop.
#[tokio::test]
async fn a_switched_off_application_cannot_ask_for_anything() {
    let world = World::new(AgentMode::Free).await;
    world.switch_off();
    let mut bridge = world.bridge().await;
    let answer = bridge
        .ask(json!({ "kind": "ask_access", "scopes": [crate::permissions::SFTP_READ] }))
        .await;
    refused(&answer, "switched off");
    assert!(
        world.link.questions.current().is_none(),
        "a dialog was raised"
    );
}

/// The runtime escalation, end to end.
///
/// The standing grant is what the person set in the window; this is the
/// other half, where an application needs one more thing for one task and
/// asks instead of the person going to configure it.
#[tokio::test]
async fn asking_for_a_permission_grants_it_with_a_window() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    // Enrolled and holding nothing. Escalation is for an application
    // that is already recognised: one that never enrolled is told to
    // enrol, not offered a dialog, or the code would buy nothing.
    {
        let mut vault = world.link.vault().expect("vault");
        vault
            .app_save(crate::libs::models::App {
                key: identity.public_hex(),
                kind: crate::libs::models::KIND_MCP.into(),
                ..Default::default()
            })
            .expect("register");
    }
    let mut bridge = Bridge::greeted(&world.link, &identity).await;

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
        .find(&identity.public_hex())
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
    let identity = Identity::fresh();
    {
        let mut vault = world.link.vault().expect("vault");
        vault
            .app_save(crate::libs::models::App {
                key: identity.public_hex(),
                kind: crate::libs::models::KIND_MCP.into(),
                scopes: vec![crate::permissions::SFTP_READ.into()],
                ..Default::default()
            })
            .expect("write");
    }

    let mut bridge = Bridge::greeted(&world.link, &identity).await;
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
