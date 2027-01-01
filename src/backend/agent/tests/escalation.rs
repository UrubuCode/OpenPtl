//! What the AI lacks is asked in the window, and only a click grants it.

use super::*;
use crate::libs::ssh::keygen;
use crate::permissions::SSH_EXEC;

const TYPED: &str = "senha-digitada-na-janela";

fn drop_scope(world: &World, scope: &'static str) {
    world.write_app(|app| app.scopes.retain(|held| held != scope));
}

fn app(world: &World) -> App {
    let vault = world.link.vault().expect("vault");
    let apps = vault.apps().expect("apps");
    apps.find(&world.identity.public_hex())
        .cloned()
        .expect("app")
}

fn profile(world: &World) -> ConnectionProfile {
    let vault = world.link.vault().expect("vault");
    vault.profile_by_id(&world.id).expect("profile")
}

fn quiet(world: &World) -> bool {
    world.link.questions.current().is_none()
}

/// A world whose server exists and is not released to the application.
async fn unreleased() -> World {
    let world = World::new(AgentMode::Free).await;
    world.allow(None);
    world
}

#[tokio::test]
async fn an_unreleased_server_is_released_by_the_yes_and_connected() {
    let world = unreleased().await;
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let question = world.question().await;
    assert!(matches!(question.kind, QuestionKind::Release { .. }));
    let shown = format!("Loja ({USER}@127.0.0.1:{})", world.server.port);
    assert_eq!(question.server, shown);
    assert!(app(&world).servers.is_empty(), "written too early");

    world.link.questions.answer(question.id, AgentAnswer::Allow);
    let answer = bridge.read().await;
    let id = answer["data"]["connection"].as_str().expect("connected");
    let released = app(&world).server(&world.id).cloned().expect("released");
    assert!(released.ask_every_command, "every command is asked");
    assert_eq!(released.pinned.address, "127.0.0.1");

    bridge.send(2, run(id, "uptime")).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert_eq!(asked, QuestionKind::Command("uptime".into()));
}

#[tokio::test]
async fn a_refused_release_writes_nothing_and_is_not_asked_again() {
    let world = unreleased().await;
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&bridge.read().await, "refused");
    assert!(app(&world).servers.is_empty());

    refused(&bridge.ask(world.connect()).await, "Do not ask again");
    assert!(quiet(&world) && app(&world).servers.is_empty());
}

#[tokio::test]
async fn a_release_is_checked_again_after_the_answer() {
    type Meanwhile = fn(&World);
    let cases: [(Meanwhile, &str); 2] = [
        (
            |w| w.edit(|p| p.host = "outro.exemplo".into()),
            "changed this server",
        ),
        (|w| w.switch_off(), "switched off"),
    ];
    for (meanwhile, reason) in cases {
        let world = unreleased().await;
        let mut bridge = world.bridge().await;
        bridge.send(1, world.connect()).await;
        let question = world.question().await;
        meanwhile(&world);
        world.link.questions.answer(question.id, AgentAnswer::Allow);
        refused(&bridge.read().await, reason);
        assert!(app(&world).servers.is_empty(), "{reason}");
    }
}

#[tokio::test]
async fn switched_off_or_locked_nothing_is_asked() {
    let world = unreleased().await;
    let mut bridge = world.bridge().await;
    world.switch_off();
    refused(&bridge.ask(world.connect()).await, "switched off");
    world.link.vault().expect("vault").lock();
    refused(&bridge.ask(world.connect()).await, "locked");
    assert!(quiet(&world));
}

#[tokio::test]
async fn a_missing_scope_is_asked_and_the_operation_goes_on() {
    let world = World::new(AgentMode::Free).await;
    drop_scope(&world, SSH_EXEC);
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let asked = world.reply(AgentAnswer::Allow).await;
    let wanted = QuestionKind::Scopes {
        ids: vec![SSH_EXEC.into()],
        renews: false,
    };
    assert_eq!(asked, wanted);
    let asked = world.reply(AgentAnswer::Allow).await;
    assert_eq!(asked, QuestionKind::Connect { free: true });
    assert!(bridge.read().await["data"]["connection"].is_string());
}

#[tokio::test]
async fn a_refused_scope_is_named_and_not_asked_again() {
    let world = World::new(AgentMode::Free).await;
    drop_scope(&world, SSH_EXEC);
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&bridge.read().await, SSH_EXEC);
    assert!(!app(&world).allows(SSH_EXEC));

    let again = json!({ "kind": "ask_access", "scopes": [SSH_EXEC] });
    for request in [world.connect(), again] {
        refused(&bridge.ask(request).await, "Do not ask again");
    }
    assert!(quiet(&world));
}

#[tokio::test]
async fn a_lapsed_window_says_the_yes_renews_it() {
    let world = World::new(AgentMode::Free).await;
    world.write_app(|app| app.allowed_until = 1);
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert!(matches!(asked, QuestionKind::Scopes { renews: true, .. }));
    assert!(bridge.read().await["error"].is_string());
    assert!(!app(&world).active());
}

#[tokio::test]
async fn organizing_asks_for_its_scope_too() {
    let world = World::new(AgentMode::Free).await;
    world.write_app(|app| app.scopes = vec![SSH_EXEC.into()]);
    let mut bridge = world.bridge().await;
    bridge.send(1, json!({ "kind": "organization" })).await;
    world.reply(AgentAnswer::Allow).await;
    assert!(bridge.read().await["data"]["connections"].is_array());
}

/// A connection with nothing to sign in with, connecting.
async fn without_credential() -> (World, Bridge, AgentQuestion) {
    let world = World::new(AgentMode::Free).await;
    world.edit(|profile| profile.password = None);
    let mut bridge = world.bridge().await;
    bridge.send(1, world.connect()).await;
    world.reply(AgentAnswer::Allow).await;
    let question = world.question().await;
    assert_eq!(question.kind, QuestionKind::Credential);
    (world, bridge, question)
}

fn seen(world: &World) -> String {
    let events = world.link.activity.events();
    format!("{events:?}{:?}", world.link.journal.snapshot())
}

#[tokio::test]
async fn a_password_typed_in_the_window_is_saved_and_never_answered() {
    let (world, mut bridge, question) = without_credential().await;
    let typed = TypedCredential {
        password: PASSWORD.into(),
        ..TypedCredential::default()
    };
    assert!(!format!("{typed:?}").contains(PASSWORD));
    world
        .link
        .give_credential(question.id, typed)
        .expect("given");
    let answer = bridge.read().await;
    assert!(answer["data"]["connection"].is_string(), "{answer}");
    assert_eq!(profile(&world).password, Some(PASSWORD.into()));
    assert!(!format!("{answer}{}", seen(&world)).contains(PASSWORD));
}

#[tokio::test]
async fn a_key_file_is_validated_saved_and_never_answered() {
    let (world, mut bridge, question) = without_credential().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let file = |name: &str, content: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, content).expect("write");
        TypedCredential {
            key_file: Some(path),
            ..TypedCredential::default()
        }
    };
    let wrong = world
        .link
        .give_credential(question.id, file("nota", "isto nao e uma chave"));
    assert!(!wrong.expect_err("not a key").contains("isto nao"));
    assert!(world
        .link
        .give_credential(question.id, TypedCredential::default())
        .is_err());
    assert_eq!(world.question().await.id, question.id, "still on screen");

    let key = keygen::generate(keygen::KeyAlgorithm::Ed25519, "t", None).expect("key");
    let private = key.private_key.expose();
    world
        .link
        .give_credential(question.id, file("id", private))
        .expect("given");
    let answer = bridge.read().await.to_string();
    let saved = profile(&world).private_key.expect("saved");
    assert_eq!(saved.expose().trim(), private.trim());
    let body = private.lines().nth(1).expect("body");
    assert!(!format!("{answer}{}", seen(&world)).contains(body));
}

#[tokio::test]
async fn a_refused_credential_saves_nothing_and_is_not_asked_again() {
    // A bare "allow" carries no credential: it is a no.
    for answer in [AgentAnswer::Refuse, AgentAnswer::Allow] {
        let (world, mut bridge, question) = without_credential().await;
        world.link.questions.answer(question.id, answer);
        refused(&bridge.read().await, "neither a password nor a key");
        assert_eq!(profile(&world).password, None);

        bridge.send(2, world.connect()).await;
        world.reply(AgentAnswer::Allow).await;
        refused(&bridge.read().await, "Do not ask again");
        assert!(quiet(&world));
    }
}

#[tokio::test]
async fn a_credential_is_not_saved_on_a_server_that_moved() {
    let (world, mut bridge, question) = without_credential().await;
    world.edit(|profile| profile.host = "outro.exemplo".into());
    let typed = TypedCredential {
        password: TYPED.into(),
        ..TypedCredential::default()
    };
    world
        .link
        .give_credential(question.id, typed)
        .expect("given");
    let answer = bridge.read().await;
    refused(&answer, "changed this server");
    assert_eq!(profile(&world).password, None);
    assert!(!format!("{answer}{}", seen(&world)).contains(TYPED));
}
