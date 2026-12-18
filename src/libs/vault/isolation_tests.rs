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

/// Listar nao traz segredo; abrir para editar traz.
///
/// A regra do projeto e que lista carrega resumo e que o conteudo completo so
/// sai do cofre para preencher um formulario. O acessor devolvia tudo e
/// confiava no mapeador para descartar: cada chamada criava uma copia em claro
/// de todo segredo do cofre, a toa.
///
/// O teste tambem confere o que mais importa: isso NAO apaga o segredo do
/// disco. Listar e salvar depois precisa preservar a credencial.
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
        .expect("salvar");

    let listados = vault.connections_list().expect("listar");
    assert_eq!(listados.len(), 1);
    assert!(listados[0].password.is_none(), "a lista trouxe a senha");
    assert!(listados[0].private_key.is_none(), "a lista trouxe a chave");
    assert_eq!(listados[0].name, "srv", "o resumo precisa vir");

    let completo = vault.profile_by_id(&salvo.id).expect("abrir para editar");
    assert_eq!(
        completo.password.as_ref().map(|v| v.expose()),
        Some("SENHA"),
        "o formulario de edicao precisa do segredo"
    );

    // E o segredo sobrevive a um salvamento depois de listar.
    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("reabrir");
    let depois = vault.profile_by_id(&salvo.id).expect("abrir de novo");
    assert_eq!(
        depois.private_key.as_ref().map(|v| v.expose()),
        Some("CHAVE"),
        "listar nao pode apagar o segredo do disco"
    );
}

/// Receber algo de outro aparelho reescreve o cofre a partir do diário. Host
/// confirmado que não chegou ao diário sumia nessa hora.
#[test]
fn trusted_hosts_reach_the_journal_and_survive_a_remote_change() {
    let storage = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(storage.path());
    vault.init("senha-mestra-longa".into()).expect("init");
    let line = "exemplo.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n";
    fs::write(vault.known_hosts_path(), line).expect("write");
    vault.capture_known_hosts().expect("capture");

    let store = vault.read_mutation_store().expect("diario");
    vault.materialize_from_store(&store).expect("materializar");
    let kept = vault.read_known_hosts_store().expect("known_hosts");
    assert!(
        kept.contains("exemplo.com"),
        "host confirmado sumiu: {kept:?}"
    );
}
