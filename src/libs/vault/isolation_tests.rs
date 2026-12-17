//! Testes de isolamento entre cofres e de arquivos locais.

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
    // Senha mestre propria: um cofre nao herda a chave do outro.
    second.init("senha-da-empresa".into()).expect("init");

    assert!(
        second.connections_list().expect("list").is_empty(),
        "o cofre novo nasce vazio"
    );
    assert_eq!(first.connections_list().expect("list").len(), 1);

    // Cada cofre tem o proprio id, que nomeia tambem a pasta remota.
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
        "a senha de outro cofre nao pode abrir este"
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

    assert!(!saved.id.is_empty(), "uma nota nova recebe UUID");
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
