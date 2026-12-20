//! Primeira conexão com o cofre trancado: código no aplicativo e senha mestre
//! na extensão.

use serde_json::json;

use super::tests::{app_key, link_in, Extension, PASSWORD};

#[test]
fn a_new_extension_pairs_and_unlocks_a_locked_vault() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    link.vault().expect("cofre").lock();
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    extension.greet(&app_key(&link));
    assert_eq!(extension.state(), "waiting");
    let unlock = json!({ "kind": "unlock", "password": PASSWORD });
    extension.ask(unlock.clone());
    assert!(!link.is_open(), "sem o código a senha não vale");

    link.confirm(&code).expect("código");
    assert!(link.pending_browser().is_none(), "a janela para de pedir");
    let locked = extension.ask(json!({ "kind": "state" }));
    assert_eq!(locked["data"]["ledger"], false, "já pode pedir a senha");
    let wrong = extension.ask(json!({ "kind": "unlock", "password": "errada" }));
    assert_eq!(wrong["kind"], "wrong_password");
    assert_eq!(extension.ask(unlock)["data"]["state"], "ready");
    let paired = link.vault().expect("cofre").browser_pairings();
    assert_eq!(paired.expect("lista").len(), 1);
}

/// Quem digitou o código sem saber a senha não ganha acesso quando o dono abre.
#[test]
fn the_code_alone_gives_nothing_when_the_owner_unlocks() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = link_in(dir.path());
    link.vault().expect("cofre").lock();
    let mut extension = Extension::new(&link);
    let code = extension.ask_to_pair();
    extension.greet(&app_key(&link));
    link.confirm(&code).expect("código");
    let opened = link.vault().expect("cofre").unlock(PASSWORD.into());
    opened.expect("abrir no aplicativo");
    let unlock = json!({ "kind": "unlock", "password": "errada" });
    assert_eq!(extension.ask(unlock)["data"]["state"], "not_paired");
}
