//! A bridge nobody knows asks for itself to be paired.

use super::*;

fn code_in(answer: &Value) -> String {
    let QuestionKind::Pairing { code } = answer_kind(answer) else {
        unreachable!()
    };
    code
}

/// The code the refusal shows the AI, read back out of the text.
fn answer_kind(answer: &Value) -> QuestionKind {
    let text = answer["error"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"));
    let after = text
        .split("code ")
        .nth(1)
        .unwrap_or_else(|| panic!("{text}"));
    QuestionKind::Pairing {
        code: after.chars().take(9).collect(),
    }
}

fn registered(world: &World, identity: &Identity) -> Option<App> {
    let vault = world.link.vault().expect("vault");
    let apps = vault.apps().expect("apps");
    apps.find(&identity.public_hex()).cloned()
}

fn list() -> Value {
    json!({ "kind": "list" })
}

/// The request reaches the window by itself, with a code both sides show,
/// and nothing is written before the person says yes.
#[tokio::test]
async fn an_unknown_bridge_opens_a_pairing_request_and_waits_for_the_yes() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    let mut bridge = Bridge::greeted(&world.link, &identity).await;

    let first = bridge.ask(list()).await;
    let question = world.question().await;

    assert_eq!(
        question.kind,
        QuestionKind::Pairing {
            code: code_in(&first)
        }
    );
    assert_eq!(question.key, identity.public_hex());
    assert!(registered(&world, &identity).is_none(), "written too early");

    world.link.questions.answer(question.id, AgentAnswer::Allow);
    let app = wait(|| registered(&world, &identity)).await;

    // Paired is recognised, and nothing more.
    assert!(app.scopes.is_empty(), "{:?}", app.scopes);
    assert!(app.servers.is_empty());
    assert_ne!(app.allowed_until, 0, "recognised forever");
    let after = bridge.ask(list()).await;
    assert_eq!(after["data"]["servers"], json!([]), "{after}");
}

/// A no is a no: nothing is written and the next call puts nothing on
/// screen, so a program cannot ask until somebody clicks by mistake.
#[tokio::test]
async fn a_refused_pairing_writes_nothing_and_cannot_be_repeated_at_once() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    let mut bridge = Bridge::greeted(&world.link, &identity).await;

    bridge.ask(list()).await;
    let question = world.question().await;
    world
        .link
        .questions
        .answer(question.id, AgentAnswer::Refuse);
    wait(|| (!world.link.pairing_pending()).then_some(())).await;

    // Another key does not get round the pause either.
    let mut other = Bridge::greeted(&world.link, &Identity::fresh()).await;
    for answer in [bridge.ask(list()).await, other.ask(list()).await] {
        refused(&answer, "did not approve");
    }
    assert!(world.link.questions.current().is_none());
    assert!(registered(&world, &identity).is_none());
}

/// One request at a time: a second call does not stack another question,
/// and a second program does not take over the one on screen.
#[tokio::test]
async fn only_one_pairing_request_is_open_at_a_time() {
    let world = World::new(AgentMode::Free).await;
    let identity = Identity::fresh();
    let mut bridge = Bridge::greeted(&world.link, &identity).await;

    let first = bridge.ask(list()).await;
    let shown = world.question().await;
    let again = bridge.ask(list()).await;
    assert_eq!(code_in(&again), code_in(&first));

    let mut other = Bridge::greeted(&world.link, &Identity::fresh()).await;
    refused(&other.ask(list()).await, "Another pairing request");
    assert_eq!(world.question().await.id, shown.id);
}
