//! Perder e não perder o acesso: casos achados na revisão.

use super::*;

/// Parar uma rodada de sincronização não é trancar o cofre.
#[tokio::test]
async fn cancelling_a_sync_leaves_the_ai_alone() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.link.vault().expect("cofre").cancel_sync();
    let done = bridge.ask(run(&id, "uptime")).await;
    assert_eq!(done["dados"]["codigo"], 0, "{done}");
    assert_eq!(world.link.screens.all().len(), 1);
    assert!(!world.link.activity.events().is_empty());
}

/// Quem conectou sob "cada comando será perguntado" continua assim até
/// conectar de novo, mesmo que o servidor passe a livre.
#[tokio::test]
async fn loosening_a_server_does_not_loosen_an_open_connection() {
    let world = World::new(AgentMode::Ask).await;
    let (mut bridge, id) = world.connected().await;
    world.allow(Some(AgentMode::Free));
    bridge.send(2, run(&id, "df")).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert_eq!(asked, QuestionKind::Command("df".into()));
    refused(&bridge.read().await, "recusou");

    // Apertar, sim, vale na hora.
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.allow(Some(AgentMode::Ask));
    bridge.send(2, run(&id, "df")).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&bridge.read().await, "recusou");
    assert!(world.server.commands().is_empty());
}

/// A rede caiu no meio: não é o mesmo que terminar.
#[tokio::test]
async fn a_dropped_connection_says_so_and_frees_its_place() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let lost = bridge.ask(run(&id, "derrubar")).await;
    let result = lost["dados"]["resultado"].to_string();
    assert!(result.contains("conexão perdida"), "{lost}");
    world.idle().await;
    refused(&bridge.ask(run(&id, "df")).await, "inexistente");

    // Parada, sem comando, também é percebida.
    let (_bridge, _) = world.connected().await;
    world.server.drop_all().await;
    world.idle().await;
}
