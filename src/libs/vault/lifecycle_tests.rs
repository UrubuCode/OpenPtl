//! Testes do ciclo de vida: rotação de senha mestre e higiene ao trancar.

use super::tests::test_vault_manager;
use super::*;
use crate::libs::models::{Note, NoteColor};
use tempfile::tempdir;

/// O defeito crítico que a auditoria achou: a troca de senha recifrava só parte
/// do cofre, deixava notas, diário e known_hosts presos à chave antiga — que já
/// não existia — e ainda devolvia erro com o disco já rechaveado.
///
/// Com a chave mestra embrulhada, trocar a senha toca 32 bytes no cabeçalho e
/// nenhum arquivo de dado. Este teste existe para que isso nunca regrida.
#[test]
fn changing_the_master_password_keeps_every_file_readable() {
    let temp_dir = tempdir().expect("temp dir");
    let storage_root = temp_dir.path().join("rotate");
    let mut vault = test_vault_manager(&storage_root);

    vault.init("senha-antiga-longa".to_string()).expect("init");

    let note = vault
        .note_save(Note {
            id: String::new(),
            title: "Segredo".to_string(),
            content: "conteudo da nota".to_string(),
            color: NoteColor::Yellow,
            pinned: false,
            created_at: 0,
            updated_at: 0,
        })
        .expect("note");

    fs::write(
        vault.known_hosts_path(),
        "example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5\n",
    )
    .expect("working known_hosts");
    vault.capture_known_hosts().expect("capture");

    vault
        .change_master_password(
            "senha-antiga-longa".to_string(),
            "senha-nova-longa".to_string(),
        )
        .expect("a troca de senha nao pode falhar");

    // Fecha e reabre com a senha nova: é onde o defeito aparecia.
    vault.lock();
    vault
        .unlock("senha-nova-longa".to_string())
        .expect("deve abrir com a senha nova");

    let notes = vault.notes_list().expect("notas legiveis apos a troca");
    assert_eq!(notes.len(), 1, "a nota sumiu na troca de senha");
    assert_eq!(notes[0].id, note.id);

    let hosts = vault.read_known_hosts_store().expect("known_hosts legivel");
    assert!(
        hosts.contains("example.com"),
        "o known_hosts foi perdido na troca de senha"
    );

    // O diário tem de continuar legível, senão todo persist seguinte falha.
    vault
        .sync_context()
        .expect("o diario precisa sobreviver a troca de senha");

    assert!(
        vault.unlock("senha-antiga-longa".to_string()).is_err() || {
            vault.lock();
            vault.unlock("senha-antiga-longa".to_string()).is_err()
        },
        "a senha antiga nao deveria mais abrir"
    );
}

/// Trancar tira do disco o known_hosts em claro, que é o inventário completo de
/// servidores.
#[test]
fn locking_removes_the_plaintext_known_hosts() {
    let temp_dir = tempdir().expect("temp dir");
    let storage_root = temp_dir.path().join("lock-kh");
    let mut vault = test_vault_manager(&storage_root);

    vault.init("senha-super-longa".to_string()).expect("init");
    fs::write(vault.known_hosts_path(), "host ssh-ed25519 AAAA\n").expect("write");
    vault.capture_known_hosts().expect("capture");
    assert!(vault.known_hosts_path().exists());

    vault.lock();
    assert!(
        !vault.known_hosts_path().exists(),
        "o inventario de servidores ficou em claro no disco depois de trancar"
    );
}
