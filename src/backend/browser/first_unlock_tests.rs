//! First connection with the vault locked: code in the application and master
//! password in the extension.

use serde_json::json;

use super::tests::{app_key, link_in, Extension, PASSWORD};

#[test]
fn a_new_extension_pairs_and_unlocks_a_locked_vault() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    link.vault().expect("vault").lock();
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    extension.greet(&app_key(&link));
    assert_eq!(extension.state(), "waiting");
    let unlock = json!({ "kind": "unlock", "password": PASSWORD });
    extension.ask(unlock.clone());
    assert!(
        !link.is_open(),
        "without the code the password does not count"
    );

    link.confirm(&code).expect("code");
    assert!(link.pending_browser().is_none(), "the window stops asking");
    let locked = extension.ask(json!({ "kind": "state" }));
    assert_eq!(
        locked["data"]["ledger"], false,
        "it may now ask for the password"
    );
    let wrong = extension.ask(json!({ "kind": "unlock", "password": "errada" }));
    assert_eq!(wrong["kind"], "wrong_password");
    assert_eq!(extension.ask(unlock)["data"]["state"], "ready");
    let paired = link.vault().expect("vault").browser_pairings();
    assert_eq!(paired.expect("list").len(), 1);
}

/// Whoever typed the code without knowing the password gets no access when the owner opens.
#[test]
fn the_code_alone_gives_nothing_when_the_owner_unlocks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    link.vault().expect("vault").lock();
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    extension.greet(&app_key(&link));
    link.confirm(&code).expect("code");
    let opened = link.vault().expect("vault").unlock(PASSWORD.into());
    opened.expect("open in the application");
    let unlock = json!({ "kind": "unlock", "password": "errada" });
    assert_eq!(extension.ask(unlock)["data"]["state"], "not_paired");
}
