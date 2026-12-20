//! Tests of isolation between vaults and of local files.

use super::tests::test_vault_manager;
use super::*;
use crate::libs::models::{Note, NoteColor};
use tempfile::tempdir;

#[test]
fn two_vaults_of_the_same_user_never_see_each_other() {
    let temp = tempdir().expect("temp dir");
    let mut registry = VaultRegistry::new_in(temp.path().to_path_buf()).expect("registry");
    let pessoal = registry.create("Pessoal").expect("create");
    let empresa = registry.create("Empresa").expect("create");

    let mut first =
        VaultManager::open_at(registry.path_of(&pessoal.id).expect("path")).expect("open");
    first.init("senha-do-pessoal".into()).expect("init");
    first
        .connection_save(ConnectionProfile {
            name: "casa".into(),
            host: "10.0.0.1".into(),
            username: "root".into(),
            ..Default::default()
        })
        .expect("save");

    let mut second =
        VaultManager::open_at(registry.path_of(&empresa.id).expect("path")).expect("open");
    // Own master password: one vault does not inherit the other's key.
    second.init("senha-da-empresa".into()).expect("init");

    assert!(
        second.connections_list().expect("list").is_empty(),
        "a new vault is born empty"
    );
    assert_eq!(first.connections_list().expect("list").len(), 1);

    // Each vault has its own id, which also names the remote folder.
    assert_eq!(first.vault_id(), pessoal.id);
    assert_eq!(second.vault_id(), empresa.id);
    assert_ne!(first.vault_id(), second.vault_id());
}

#[test]
fn a_vault_never_opens_with_the_password_of_another() {
    let temp = tempdir().expect("temp dir");
    let mut registry = VaultRegistry::new_in(temp.path().to_path_buf()).expect("registry");
    let empresa = registry.create("Empresa").expect("create");

    let path = registry.path_of(&empresa.id).expect("path");
    let mut vault = VaultManager::open_at(path.clone()).expect("open");
    vault.init("senha-da-empresa".into()).expect("init");
    vault.lock();

    assert!(
        vault.unlock("senha-do-pessoal".into()).is_err(),
        "another vault's password must not open this one"
    );
    assert!(vault.unlock("senha-da-empresa".into()).is_ok());
}

#[test]
fn notes_round_trip_through_encrypted_store() {
    let storage = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(storage.path());
    vault.init("senha-mestra-longa".into()).expect("init");

    let saved = vault
        .note_save(Note {
            title: "Rotina de deploy".into(),
            content: "1. build\n2. publicar".into(),
            color: NoteColor::Blue,
            pinned: true,
            ..Default::default()
        })
        .expect("save");

    assert!(!saved.id.is_empty(), "a new note gets a UUID");
    assert!(saved.created_at > 0);

    vault.lock();
    vault.unlock("senha-mestra-longa".into()).expect("unlock");

    let notes = vault.notes_list().expect("list");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].title, "Rotina de deploy");
    assert_eq!(notes[0].color, NoteColor::Blue);
    assert!(notes[0].pinned);
}

#[test]
fn notes_file_never_stores_content_in_clear() {
    let storage = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(storage.path());
    vault.init("senha-mestra-longa".into()).expect("init");

    vault
        .note_save(Note {
            title: "credencial".into(),
            content: "segredo-em-texto-claro".into(),
            ..Default::default()
        })
        .expect("save");

    let raw = fs::read(storage.path().join(NOTES_FILE_NAME)).expect("notes.bin");
    let haystack = String::from_utf8_lossy(&raw);
    assert!(!haystack.contains("segredo-em-texto-claro"));
    assert!(!haystack.contains("credencial"));
}

#[test]
fn pinned_notes_come_first() {
    let storage = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(storage.path());
    vault.init("senha-mestra-longa".into()).expect("init");

    vault
        .note_save(Note {
            title: "comum".into(),
            ..Default::default()
        })
        .expect("save");
    vault
        .note_save(Note {
            title: "fixada".into(),
            pinned: true,
            ..Default::default()
        })
        .expect("save");

    let notes = vault.notes_list().expect("list");
    assert_eq!(notes[0].title, "fixada");
}

/// Listing brings no secret; opening to edit does.
///
/// The project rule is that a list carries a summary and the full content only
/// leaves the vault to fill a form. The accessor returned everything and
/// trusted the mapper to discard: every call created a clear copy
/// of every secret in the vault, for nothing.
///
/// The test also checks what matters most: this does NOT erase the secret from
/// disk. Listing and then saving must preserve the credential.
#[test]
fn listing_carries_no_secret_but_editing_does() {
    use crate::libs::models::{ConnectionProfile, ConnectionProtocol};

    let temp = tempdir().expect("temp");
    let mut vault = test_vault_manager(&temp.path().join("resumo"));
    vault.init("senha-super-longa".to_string()).expect("init");

    let salvo = vault
        .connection_save(ConnectionProfile {
            id: String::new(),
            name: "srv".to_string(),
            host: "10.0.0.1".to_string(),
            port: 22,
            username: "root".to_string(),
            password: Some("SENHA".into()),
            private_key: Some("CHAVE".into()),
            keychain_id: None,
            remote_path: None,
            protocols: vec![ConnectionProtocol::Ssh],
        })
        .expect("save");

    let listados = vault.connections_list().expect("list");
    assert_eq!(listados.len(), 1);
    assert!(
        listados[0].password.is_none(),
        "the list brought the password"
    );
    assert!(
        listados[0].private_key.is_none(),
        "the list brought the key"
    );
    assert_eq!(listados[0].name, "srv", "the summary must come");

    let completo = vault.profile_by_id(&salvo.id).expect("open to edit");
    assert_eq!(
        completo.password.as_ref().map(|v| v.expose()),
        Some("SENHA"),
        "the edit form needs the secret"
    );

    // And the secret survives a save after listing.
    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("reopen");
    let depois = vault.profile_by_id(&salvo.id).expect("open again");
    assert_eq!(
        depois.private_key.as_ref().map(|v| v.expose()),
        Some("CHAVE"),
        "listing must not erase the secret from disk"
    );
}

/// Receiving something from another device rewrites the vault from the journal. A confirmed
/// host that did not reach the journal vanished at that moment.
#[test]
fn trusted_hosts_reach_the_journal_and_survive_a_remote_change() {
    let storage = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(storage.path());
    vault.init("senha-mestra-longa".into()).expect("init");
    let line = "exemplo.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n";
    fs::write(vault.known_hosts_path(), line).expect("write");
    vault.capture_known_hosts().expect("capture");

    let store = vault.read_mutation_store().expect("journal");
    vault.materialize_from_store(&store).expect("materialize");
    let kept = vault.read_known_hosts_store().expect("known_hosts");
    assert!(
        kept.contains("exemplo.com"),
        "confirmed host vanished: {kept:?}"
    );
}
