//! Organizing connections through the AI.

use super::*;

fn change(action: &str, mut fields: Value) -> Value {
    fields["action"] = json!(action);
    json!({ "kind": "change", "change": fields })
}

const READ: &str = crate::permissions::CONNECTIONS_READ;
const WRITE: &str = crate::permissions::CONNECTIONS_WRITE;
const IMPORT: &str = crate::permissions::CONNECTIONS_IMPORT;

fn holding(world: &World, scopes: &[&str]) {
    world.write_app(|app| {
        app.scopes = scopes.iter().map(|id| id.to_string()).collect();
    });
}

async fn manager() -> (World, Bridge) {
    let world = World::new(AgentMode::Ask).await;
    let bridge = world.bridge().await;
    (world, bridge)
}

/// Every operation of organizing, with the scope it asks for. All of them
/// are valid against the world as it starts, so each one gets to the window.
fn operations(world: &World) -> Vec<(Value, &'static str)> {
    let one = json!({ "connections": [world.id] });
    let moved = json!({ "connections": [world.id], "group": ["Clientes"] });
    let rename = json!({ "id": world.id, "name": "Loja 2" });
    let new = json!({ "address": "novo.exemplo" });
    let renamed = json!({ "group": ["Velhas"], "name": "Novas" });
    let folder = |name: &str| json!({ "group": [name] });
    vec![
        (change("save_connection", new), WRITE),
        (change("save_connection", rename), WRITE),
        (change("move_connections", moved), WRITE),
        (change("delete_connections", one), WRITE),
        (change("create_group", folder("Outras")), WRITE),
        (change("edit_group", renamed), WRITE),
        (change("delete_group", folder("Velhas")), WRITE),
        (change("clear_connections", json!({})), WRITE),
    ]
}

/// Every scope there is except `missing`: one that is close is not enough.
fn all_but(missing: &str) -> Vec<&'static str> {
    let every = crate::permissions::CATALOGUE.iter();
    every
        .map(|scope| scope.id)
        .filter(|id| *id != missing)
        .collect()
}

fn total(world: &World) -> usize {
    let vault = world.link.vault().expect("vault");
    vault.connections_list().expect("list").len()
}

fn folder_of(world: &World, id: &str) -> String {
    let vault = world.link.vault().expect("vault");
    let tree = vault.group_tree().expect("folders");
    tree.label(tree.group_of(id))
}

/// A paired application holds nothing: each operation asks for its scope, and
/// a no is not asked twice.
#[tokio::test]
async fn an_application_holding_nothing_is_refused_everywhere() {
    let (world, mut bridge) = manager().await;
    holding(&world, &[]);
    let mut requests = operations(&world);
    requests.push((json!({ "kind": "organization" }), READ));
    requests.push((json!({ "kind": "import_termius" }), IMPORT));
    for (id, (request, scope)) in requests.into_iter().enumerate() {
        bridge.send(id as u64, request).await;
        // Only the first of each scope reaches the window.
        if id == 0 || scope != WRITE {
            let asked = world.reply(AgentAnswer::Refuse).await;
            assert!(matches!(asked, QuestionKind::Scopes { .. }));
        }
        let answer = bridge.read().await;
        refused(&answer, &format!("Missing permission: {scope}."));
        assert!(world.link.questions.current().is_none(), "{answer}");
    }
    assert_eq!(total(&world), 2);
}

#[tokio::test]
async fn every_other_scope_together_does_not_stand_in_for_the_one_needed() {
    let (world, mut bridge) = manager().await;
    let mut requests = operations(&world);
    requests.push((json!({ "kind": "organization" }), READ));
    requests.push((json!({ "kind": "import_termius" }), IMPORT));
    for (id, (request, scope)) in requests.into_iter().enumerate() {
        holding(&world, &all_but(scope));
        bridge.send(id as u64, request).await;
        if id == 0 || scope != WRITE {
            world.reply(AgentAnswer::Refuse).await;
        }
        refused(&bridge.read().await, scope);
    }
}

/// The scope alone gets as far as the window, and no further.
#[tokio::test]
async fn with_the_scope_each_change_still_waits_for_the_yes() {
    let (world, mut bridge) = manager().await;
    let folder = world
        .link
        .vault()
        .expect("vault")
        .group_at(&["Velhas".into()]);
    folder.expect("folder");
    holding(&world, &[WRITE]);
    for (id, (request, _)) in operations(&world).into_iter().enumerate() {
        bridge.send(id as u64, request).await;
        let asked = world.reply(AgentAnswer::Refuse).await;
        assert!(matches!(asked, QuestionKind::Change { .. }));
        assert!(bridge.read().await["error"].is_string());
    }
    assert_eq!(total(&world), 2, "nothing was done");
}

/// The list reads, so it asks no question: the scope is all there is to it.
#[tokio::test]
async fn reading_lists_every_connection_and_never_shows_a_secret() {
    let (world, mut bridge) = manager().await;
    holding(&world, &[READ]);
    bridge.send(1, json!({ "kind": "organization" })).await;
    let answer = bridge.read().await;
    let items = answer["data"]["connections"].as_array().expect("list");
    assert_eq!(items.len(), 2, "the unreleased ones too");
    assert!(items.iter().all(|item| item["credential"] == true));
    assert!(!answer.to_string().contains(PASSWORD));

    // Turning the application off turns this off with it.
    world.switch_off();
    bridge.send(2, json!({ "kind": "organization" })).await;
    refused(&bridge.read().await, "switched off");
}

#[tokio::test]
async fn importing_with_the_scope_shows_the_window_first() {
    // Made-up data: neither the Termius of this computer nor its key is read.
    let rehearsal = tempfile::tempdir().expect("temp dir");
    crate::libs::termius::write_sample(&rehearsal.path().join("termius"));
    std::env::set_var("OPENPTL_E2E_DIR", rehearsal.path());

    let (world, mut bridge) = manager().await;
    holding(&world, &[IMPORT]);
    bridge.send(1, json!({ "kind": "import_termius" })).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert!(matches!(asked, QuestionKind::Change { .. }));
    assert!(bridge.read().await["error"].is_string());
    assert_eq!(total(&world), 2);
}

#[tokio::test]
async fn moving_asks_first_and_makes_the_folders() {
    let (world, mut bridge) = manager().await;
    let request = || {
        let path = ["Clientes", "Marke"];
        change(
            "move_connections",
            json!({ "connections": [world.id], "group": path }),
        )
    };
    bridge.send(1, request()).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    let QuestionKind::Change {
        detail,
        destructive,
    } = asked
    else {
        panic!("wrong question");
    };
    assert!(detail.contains("Loja") && !destructive);
    assert!(bridge.read().await["error"].is_string());
    assert_eq!(folder_of(&world, &world.id), "");
    assert!(world
        .link
        .vault()
        .expect("vault")
        .group_tree()
        .expect("folders")
        .all()
        .is_empty());

    bridge.send(2, request()).await;
    world.reply(AgentAnswer::Allow).await;
    assert!(bridge.read().await["data"].is_object());
    assert_eq!(folder_of(&world, &world.id), "Clientes / Marke");

    let up = json!({ "group": ["Clientes", "Marke"], "name": "Lojas", "inside": [] });
    bridge.send(3, change("edit_group", up)).await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    assert_eq!(folder_of(&world, &world.id), "Lojas");
    bridge
        .send(4, change("delete_group", json!({ "group": ["Lojas"] })))
        .await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    assert_eq!(
        (folder_of(&world, &world.id).as_str(), total(&world)),
        ("", 2)
    );
}

/// Otherwise the AI would point the server somewhere else and send the password
/// there.
#[tokio::test]
async fn a_new_address_warns_and_takes_the_release_away() {
    let (world, mut bridge) = manager().await;
    let rename = json!({ "id": world.id, "name": "Loja 2" });
    bridge.send(1, change("save_connection", rename)).await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    let released = || {
        let vault = world.link.vault().expect("vault");
        let apps = vault.apps().expect("read");
        apps.apps.iter().any(|app| app.server(&world.id).is_some())
    };
    assert!(released(), "only the name changed");

    let away = json!({ "id": world.id, "address": "outro.exemplo" });
    bridge.send(2, change("save_connection", away)).await;
    let QuestionKind::Change { detail, .. } = world.reply(AgentAnswer::Allow).await else {
        panic!("wrong question");
    };
    assert!(detail.contains("127.0.0.1 → outro.exemplo") && detail.contains("password"));
    bridge.read().await;
    assert!(!released());
    let saved = world.link.vault().expect("vault").profile_by_id(&world.id);
    assert!(saved.expect("perfil").password.is_some());

    let new = json!({ "address": "novo.exemplo", "group": ["Novas"] });
    bridge.send(3, change("save_connection", new)).await;
    world.reply(AgentAnswer::Allow).await;
    let answer = bridge.read().await;
    let id = answer["data"]["id"].as_str().expect("id");
    assert_eq!(folder_of(&world, id), "Novas");
    bridge.send(4, change("save_connection", json!({}))).await;
    assert!(bridge.read().await["error"].is_string(), "no address");
}

#[tokio::test]
async fn deleting_shows_what_goes_and_a_yes_covers_only_that() {
    let (world, mut bridge) = manager().await;
    bridge.send(1, change("clear_connections", json!({}))).await;
    let question = world.question().await;
    let QuestionKind::Change {
        detail,
        destructive,
    } = &question.kind
    else {
        panic!("wrong question");
    };
    assert!(*destructive && detail.contains("Loja") && detail.contains("Escondido"));
    // The user adds another one with the question open.
    let late = ConnectionProfile {
        host: "depois.exemplo".into(),
        ..ConnectionProfile::default()
    };
    let saved = world.link.vault().expect("vault").connection_save(late);
    saved.expect("save");
    world.link.questions.answer(question.id, AgentAnswer::Allow);
    assert!(bridge.read().await["error"].is_string());
    assert_eq!(total(&world), 3);

    let one = json!({ "connections": [world.id] });
    bridge
        .send(2, change("delete_connections", one.clone()))
        .await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    assert_eq!(total(&world), 2);
    bridge.send(3, change("delete_connections", one)).await;
    assert!(bridge.read().await["error"].is_string(), "no longer exists");
    bridge.send(4, change("clear_connections", json!({}))).await;
    // Taking the permission away with the question on screen outweighs the yes.
    let question = world.question().await;
    holding(&world, &[]);
    world.link.questions.answer(question.id, AgentAnswer::Allow);
    refused(&bridge.read().await, WRITE);
    assert_eq!(total(&world), 2);
    holding(&world, &[WRITE]);
    bridge.send(5, change("clear_connections", json!({}))).await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    assert_eq!(total(&world), 0);
}
