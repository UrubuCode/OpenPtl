//! Organizar conexões pela IA.

use super::*;

fn change(action: &str, mut fields: Value) -> Value {
    fields["action"] = json!(action);
    json!({ "kind": "change", "change": fields })
}

async fn manager() -> (World, Bridge) {
    let world = World::new(AgentMode::Ask).await;
    world.link.save_manage(true).expect("permitir");
    let bridge = world.bridge().await;
    (world, bridge)
}

fn total(world: &World) -> usize {
    let vault = world.link.vault().expect("cofre");
    vault.connections_list().expect("lista").len()
}

fn folder_of(world: &World, id: &str) -> String {
    let vault = world.link.vault().expect("cofre");
    let tree = vault.group_tree().expect("pastas");
    tree.label(tree.group_of(id))
}

#[tokio::test]
async fn managing_has_its_own_permission_and_never_shows_a_secret() {
    let world = World::new(AgentMode::Ask).await;
    let mut bridge = world.bridge().await;
    let refused = [
        json!({ "kind": "organization" }),
        change("clear_connections", json!({})),
        json!({ "kind": "import_termius" }),
    ];
    for (id, request) in refused.into_iter().enumerate() {
        bridge.send(id as u64, request).await;
        let answer = bridge.read().await;
        let text = answer["error"].as_str().unwrap_or_default();
        assert!(text.contains("página IA"), "{answer}");
    }
    assert!(world.link.questions.current().is_none());

    world.link.save_manage(true).expect("permitir");
    bridge.send(9, json!({ "kind": "organization" })).await;
    let answer = bridge.read().await;
    let items = answer["data"]["connections"].as_array().expect("lista");
    assert_eq!(items.len(), 2, "também as não liberadas");
    assert!(items.iter().all(|item| item["credential"] == true));
    assert!(!answer.to_string().contains(PASSWORD));

    // Desligar o uso por IA desliga isto junto.
    let off = AgentAccess::default();
    world.link.save_access(&off).expect("desligar");
    bridge.send(10, json!({ "kind": "organization" })).await;
    assert!(bridge.read().await["error"].is_string());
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
        panic!("pergunta errada");
    };
    assert!(detail.contains("Loja") && !destructive);
    assert!(bridge.read().await["error"].is_string());
    assert_eq!(folder_of(&world, &world.id), "");
    assert!(world
        .link
        .vault()
        .expect("cofre")
        .group_tree()
        .expect("pastas")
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

/// Senão a IA apontaria o servidor para outro lugar e mandaria a senha para lá.
#[tokio::test]
async fn a_new_address_warns_and_takes_the_release_away() {
    let (world, mut bridge) = manager().await;
    let rename = json!({ "id": world.id, "name": "Loja 2" });
    bridge.send(1, change("save_connection", rename)).await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    let released = || {
        let vault = world.link.vault().expect("cofre");
        let access = vault.agent_access().expect("ler");
        access.mode_of(&world.id).is_some()
    };
    assert!(released(), "só o nome mudou");

    let away = json!({ "id": world.id, "address": "outro.exemplo" });
    bridge.send(2, change("save_connection", away)).await;
    let QuestionKind::Change { detail, .. } = world.reply(AgentAnswer::Allow).await else {
        panic!("pergunta errada");
    };
    assert!(detail.contains("127.0.0.1 → outro.exemplo") && detail.contains("senha"));
    bridge.read().await;
    assert!(!released());
    let saved = world.link.vault().expect("cofre").profile_by_id(&world.id);
    assert!(saved.expect("perfil").password.is_some());

    let new = json!({ "address": "novo.exemplo", "group": ["Novas"] });
    bridge.send(3, change("save_connection", new)).await;
    world.reply(AgentAnswer::Allow).await;
    let answer = bridge.read().await;
    let id = answer["data"]["id"].as_str().expect("id");
    assert_eq!(folder_of(&world, id), "Novas");
    bridge.send(4, change("save_connection", json!({}))).await;
    assert!(bridge.read().await["error"].is_string(), "sem endereço");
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
        panic!("pergunta errada");
    };
    assert!(*destructive && detail.contains("Loja") && detail.contains("Escondido"));
    // O usuário cadastra outra com a pergunta aberta.
    let late = ConnectionProfile {
        host: "depois.exemplo".into(),
        ..ConnectionProfile::default()
    };
    let saved = world.link.vault().expect("cofre").connection_save(late);
    saved.expect("gravar");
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
    assert!(bridge.read().await["error"].is_string(), "já não existe");
    bridge.send(4, change("clear_connections", json!({}))).await;
    // Tirar a permissão com a pergunta na tela vale mais que o sim.
    let question = world.question().await;
    world.link.save_manage(false).expect("tirar");
    world.link.questions.answer(question.id, AgentAnswer::Allow);
    assert!(bridge.read().await["error"].is_string());
    world.link.save_manage(true).expect("permitir");
    bridge.send(5, change("clear_connections", json!({}))).await;
    world.reply(AgentAnswer::Allow).await;
    bridge.read().await;
    assert_eq!(total(&world), 0);
}
