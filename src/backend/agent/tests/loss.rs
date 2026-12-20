//! Losing and not losing access: cases found in review.

use super::*;

/// Stopping a sync round is not locking the vault.
#[tokio::test]
async fn cancelling_a_sync_leaves_the_ai_alone() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.link.vault().expect("vault").cancel_sync();
    let done = bridge.ask(run(&id, "uptime")).await;
    assert_eq!(done["data"]["exit_code"], 0, "{done}");
    assert_eq!(world.link.screens.all().len(), 1);
    assert!(!world.link.activity.events().is_empty());
}

/// Whoever connected under "every command will be asked about" stays that way
/// until connecting again, even if the server becomes free.
#[tokio::test]
async fn loosening_a_server_does_not_loosen_an_open_connection() {
    let world = World::new(AgentMode::Ask).await;
    let (mut bridge, id) = world.connected().await;
    world.allow(Some(AgentMode::Free));
    bridge.send(2, run(&id, "df")).await;
    let asked = world.reply(AgentAnswer::Refuse).await;
    assert_eq!(asked, QuestionKind::Command("df".into()));
    refused(&bridge.read().await, "refused");

    // Tightening, on the other hand, applies at once.
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    world.allow(Some(AgentMode::Ask));
    bridge.send(2, run(&id, "df")).await;
    world.reply(AgentAnswer::Refuse).await;
    refused(&bridge.read().await, "refused");
    assert!(world.server.commands().is_empty());
}

/// The network dropped midway: that is not the same as finishing.
#[tokio::test]
async fn a_dropped_connection_says_so_and_frees_its_place() {
    let world = World::new(AgentMode::Free).await;
    let (mut bridge, id) = world.connected().await;
    let lost = bridge.ask(run(&id, "derrubar")).await;
    let result = lost["data"]["result"].to_string();
    assert!(result.contains("connection lost"), "{lost}");
    world.idle().await;
    refused(&bridge.ask(run(&id, "df")).await, "does not exist");

    // Dropped, with no command running, is also noticed.
    let (_bridge, _) = world.connected().await;
    world.server.drop_all().await;
    world.idle().await;
}
