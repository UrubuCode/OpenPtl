mod loss;
mod manage;

use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};

use super::connections::Stop;
use super::*;
use crate::libs::known_hosts::{render_trusted_hosts, TrustedHost};
use crate::libs::models::{AgentMode, AgentServer, ConnectionProfile};
use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};

const MASTER: &str = "senha-mestra-longa";

struct World {
    dir: tempfile::TempDir,
    link: Arc<AgentLink>,
    server: TestServer,
    /// "Loja", liberado. "Escondido" existe e não está.
    id: String,
}

impl World {
    async fn new(mode: AgentMode) -> Self {
        let server = TestServer::start().await;
        let dir = tempfile::tempdir().expect("temp dir");
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("abrir");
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
            vault.connection_save(profile).expect("perfil").id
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
        self.link.save_access(&access).expect("permitir");
    }

    fn edit(&self, change: impl FnOnce(&mut ConnectionProfile)) {
        let mut vault = self.link.vault().expect("cofre");
        let mut profile = vault.profile_by_id(&self.id).expect("perfil");
        change(&mut profile);
        vault.connection_save(profile).expect("editar");
    }

    fn trust_only(&self, hosts: &[TrustedHost]) {
        let mut vault = self.link.vault().expect("cofre");
        for host in vault.trusted_hosts().expect("hosts") {
            let line = render_trusted_hosts(&[host]);
            vault.revoke_known_host(line.trim()).expect("tirar");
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
        let mut bridge = Bridge::raw(&self.link);
        let hello = json!({ "tipo": "ola", "versao": 1, "agente": "Claude\u{202e} Code<b>" });
        bridge.write(hello).await;
        assert_eq!(bridge.read().await["tipo"], "ola");
        bridge
    }

    fn connect(&self) -> Value {
        json!({ "tipo": "conectar", "servidor": self.id })
    }

    /// Ponte já conectada no servidor.
    async fn connected(&self) -> (Bridge, String) {
        let mut bridge = self.bridge().await;
        bridge.send(1, self.connect()).await;
        self.reply(AgentAnswer::Allow).await;
        let answer = bridge.read().await;
        let id = answer["dados"]["conexao"].as_str();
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
    found.expect("tempo esgotado")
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

    async fn write(&mut self, message: Value) {
        let line = format!("{message}\n");
        let sent = self.output.write_all(line.as_bytes()).await;
        sent.expect("enviar");
    }

    async fn send(&mut self, id: u64, mut request: Value) {
        request["id"] = json!(id);
        self.write(request).await;
    }

    /// `Null` quando o outro lado fechou.
    async fn read(&mut self) -> Value {
        let mut line = String::new();
        let reading = self.input.read_line(&mut line);
        let read = tokio::time::timeout(Duration::from_secs(10), reading).await;
        read.expect("tempo esgotado").expect("ler");
        serde_json::from_str(&line).unwrap_or_default()
    }

    async fn ask(&mut self, request: Value) -> Value {
        self.send(9, request).await;
        self.read().await
    }

    async fn cancel(&mut self, id: u64) {
        self.write(json!({ "tipo": "cancelar", "alvo": id })).await;
    }
}

fn run(connection: &str, command: &str) -> Value {
    json!({ "tipo": "executar", "conexao": connection, "comando": command })
}

#[track_caller]
fn refused(answer: &Value, reason: &str) {
    let text = answer["erro"].as_str().unwrap_or_default();
    assert!(text.contains(reason), "{answer}");
}

#[tokio::test]
async fn off_or_locked_the_channel_says_only_that() {
    let world = World::new(AgentMode::Ask).await;
    let mut bridge = world.bridge().await;
    let list = json!({ "tipo": "listar" });
    let found = bridge.ask(list.clone()).await;
    let expected = json!({ "servidores": [{ "id": world.id, "nome": "Loja" }] });
    assert_eq!(found["dados"], expected);

    let off = AgentAccess::default();
    world.link.save_access(&off).expect("desligar");
    refused(&bridge.ask(list.clone()).await, "desligado");
    world.link.vault().expect("cofre").lock();
    refused(&bridge.ask(list).await, "trancado");
}

#[tokio::test]
async fn a_server_that_was_not_released_does_not_exist() {
    let world = World::new(AgentMode::Free).await;
    let all = world.link.vault().expect("cofre").connections_list();
    let all = all.expect("lista");
    let hidden = all.iter().find(|p| p.name == "Escondido").expect("perfil");
    let mut bridge = world.bridge().await;
    for id in [hidden.id.as_str(), "inventado"] {
        let request = json!({ "tipo": "conectar", "servidor": id });
        refused(&bridge.ask(request).await, "não liberado");
    }
    assert!(world.link.questions.current().is_none());
}

#[tokio::test]
async fn each_command_is_confirmed_and_a_no_never_reaches_the_server() {
    let world = World::new(AgentMode::Ask).await;
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let question = world.question().await;
    assert_eq!(question.agent, "Claude Codeb", "sem truque de exibição");
    assert_eq!(question.kind, QuestionKind::Connect { free: false });
    assert!(question.server.contains("maria@127.0.0.1"));
    // Resposta a uma pergunta antiga não vale para esta.
    let old = question.id - 1;
    world.link.questions.answer(old, AgentAnswer::Allow);
    assert_eq!(world.question().await.id, question.id);
    world.reply(AgentAnswer::Allow).await;
    let answer = bridge.read().await;
    let id = answer["dados"]["conexao"].as_str().expect("id");

    let tricky = "echo a\nrm -rf \u{200b}/tmp/x";
    bridge.send(2, run(id, tricky)).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert_eq!(asked, QuestionKind::Command(tricky.into()));
    refused(&bridge.read().await, "recusou");
    assert!(world.server.commands().is_empty());

    bridge.send(3, run(id, "misto")).await;
    world.reply(AgentAnswer::AllowAll).await;
    let done = bridge.read().await;
    assert_eq!(done["dados"]["codigo"], 3);
    assert_eq!(done["dados"]["saida"]["texto"], "saida");
    assert_eq!(done["dados"]["erros"]["texto"], "erro");
    // "Permitir tudo" vale aqui, sem nova pergunta, e só nesta conexão.
    assert_eq!(bridge.ask(run(id, "uptime")).await["dados"]["codigo"], 0);
    let (mut other, second) = world.connected().await;
    other.send(4, run(&second, "df")).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&other.read().await, "recusou");
    // Uma ponte não usa a conexão de outra.
    refused(&other.ask(run(id, "df")).await, "inexistente");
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
    let asked = questions.ask(kind, "s", "a", limit, &Stop::default()).await;
    assert!(asked.is_err_and(|text| text.contains("a tempo")));
    assert!(questions.current().is_none());
}

#[tokio::test]
async fn giving_up_takes_the_question_away_and_stops_the_command() {
    let world = World::new(AgentMode::Ask).await;
    let (mut bridge, id) = world.connected().await;
    bridge.send(5, run(&id, "parado")).await;
    let question = world.question().await;
    bridge.cancel(5).await;
    refused(&bridge.read().await, "cancelado");
    world.link.questions.answer(question.id, AgentAnswer::Allow);
    assert!(world.server.commands().is_empty());

    bridge.send(6, run(&id, "parado")).await;
    world.reply(AgentAnswer::Allow).await;
    world.server.received("parado").await;
    bridge.cancel(6).await;
    let stopped = bridge.read().await["dados"]["resultado"].to_string();
    assert!(stopped.contains("interrompido"), "{stopped}");

    // A ponte some com uma pergunta na tela.
    bridge.send(7, run(&id, "df")).await;
    world.question().await;
    drop(bridge);
    world.idle().await;

    // E com a de conectar, quando ainda não há conexão para cair junto.
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.question().await;
    drop(bridge);
    world.idle().await;
}

/// Todos os jeitos de perder o acesso, com um comando em andamento.
#[tokio::test]
async fn losing_access_closes_the_connection_at_once() {
    type Cut = fn(&World);
    let cuts: [(&str, Cut); 5] = [
        ("botão", |world| world.link.cut()),
        ("trancar", |world| {
            world.link.vault().expect("cofre").lock();
        }),
        ("trocar de cofre", |world| {
            let path = world.dir.path().join("outro");
            let mut vault = world.link.vault().expect("cofre");
            *vault = VaultManager::open_at(path).expect("outro");
        }),
        ("tirar a liberação", |world| world.allow(None)),
        ("desligar", |world| {
            let off = AgentAccess::default();
            world.link.save_access(&off).expect("desligar");
        }),
    ];
    for (name, cut) in cuts {
        let world = World::new(AgentMode::Free).await;
        let (mut bridge, id) = world.connected().await;
        bridge.send(2, run(&id, "parado")).await;
        world.server.received("parado").await;
        cut(&world);
        let stopped = bridge.read().await;
        assert!(stopped["dados"]["resultado"].is_string(), "{name}");
        world.idle().await;
        let after = bridge.ask(run(&id, "depois")).await;
        assert!(after["erro"].is_string(), "{name}: {after}");
        assert_eq!(world.server.commands(), ["parado"], "{name}");
    }
}

#[tokio::test]
async fn the_user_watches_it_live_and_closing_the_screen_cuts() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let screens = world.link.screens.all();
    assert_eq!(screens.len(), 1);
    assert!(screens[0].id == id && screens[0].title.starts_with("IA · Loja"));
    let shows = |text: &str| {
        let rows = world.link.screens.rows(&id);
        let line = |row: &crate::libs::terminal::Row| -> String {
            row.spans.iter().map(|span| span.text.as_str()).collect()
        };
        rows.iter()
            .any(|row| line(row).contains(text))
            .then_some(())
    };
    // Ainda está rodando, e a saída já aparece.
    bridge.send(2, run(&id, "enxurrada")).await;
    wait(|| shows("xxxxxxxx")).await;
    assert_eq!(world.link.connections.names(), ["Loja"]);

    world.link.close_screen(&id);
    assert!(bridge.read().await["dados"]["resultado"].is_string());
    world.idle().await;
    assert!(world.link.screens.all().is_empty());

    // Encerrada pela IA, a tela fica para o usuário ler, até trancar.
    let (mut bridge, id) = world.connected().await;
    bridge.ask(run(&id, "misto")).await;
    bridge
        .ask(json!({ "tipo": "desconectar", "conexao": id }))
        .await;
    let ended = || {
        let rows = format!("{:?}", world.link.screens.rows(&id));
        (rows.contains("saida") && rows.contains("Conexão encerrada")).then_some(())
    };
    wait(ended).await;
    world.link.vault().expect("cofre").lock();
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
            world.link.vault().expect("cofre").lock();
        } else {
            world.link.cut();
        }
        refused(&bridge.read().await, "cancelado");
        world.idle().await;
        assert_eq!(world.link.activity.events().is_empty(), locks);
    }
}

#[tokio::test]
async fn an_edited_server_asks_to_connect_again() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.edit(|profile| profile.host = "10.0.0.1".into());
    refused(&bridge.ask(run(&id, "df")).await, "mudou");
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
        panic!("esperava a identidade do servidor");
    };
    assert!(fingerprint.contains("SHA256:"));
    assert!(bridge.read().await["dados"]["conexao"].is_string());
    let hosts = world.link.vault().expect("cofre").trusted_hosts();
    assert_eq!(hosts.expect("hosts").len(), 1);

    let mut changed = TestServer::start().await.host_key;
    changed.port = known.port;
    world.trust_only(&[changed]);
    bridge.send(2, world.connect()).await;
    world.reply(AgentAnswer::Allow).await;
    refused(&bridge.read().await, "identidade deste servidor mudou");
    assert!(world.link.questions.current().is_none());
}

#[tokio::test]
async fn the_credential_never_shows_up() {
    const WRONG: &str = "credencial-errada";
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let mut seen = bridge.ask(run(&id, "misto")).await.to_string();
    // O servidor recusa a errada, e a recusa não a repete.
    world.edit(|profile| profile.password = Some(WRONG.into()));
    bridge.send(3, world.connect()).await;
    world.reply(AgentAnswer::Allow).await;
    let failed = bridge.read().await;
    refused(&failed, "recusou o usuário ou a credencial");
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
    let hello = json!({ "tipo": "ola", "versao": 99, "agente": "x" });
    old.write(hello).await;
    assert_eq!(old.read().await["tipo"], "versao_incompativel");
    let mut rude = Bridge::raw(&world.link);
    rude.write(json!({ "tipo": "listar", "id": 1 })).await;
    assert_eq!(rude.read().await, Value::Null, "nada antes do cumprimento");
}
