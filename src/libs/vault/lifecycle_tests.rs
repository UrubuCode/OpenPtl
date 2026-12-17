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
    let session = vault
        .begin_sync()
        .expect("o diario precisa sobreviver a troca de senha");
    vault
        .sync_cursor(&session)
        .expect("o cursor precisa sobreviver a troca de senha");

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

/// Trancar derruba a sessão: uma rodada em voo nao escreve mais nada.
#[test]
fn locking_invalidates_an_open_sync_session() {
    let temp_dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&temp_dir.path().join("sessao"));
    vault.init("senha-super-longa".to_string()).expect("init");

    let session = vault.begin_sync().expect("sessao");
    assert!(vault.sync_cursor(&session).is_ok());
    assert!(!session.cancel.is_cancelled());

    vault.lock();

    assert!(
        session.cancel.is_cancelled(),
        "trancar precisa cancelar a rodada em voo"
    );
    assert!(
        vault
            .quarantine_files(&session, &["x".to_string()])
            .is_err(),
        "sessao vencida nao pode escrever no diario"
    );
}

/// O caso que motivou tudo: a sessao do cofre A nao pode escrever no cofre B.
///
/// Antes, trocar de cofre no meio de uma rodada materializava os lotes de A
/// dentro de B e subia a fila de B para a pasta de A, cifrada com a chave de A.
#[test]
fn a_session_from_one_vault_cannot_write_to_another() {
    let temp_dir = tempdir().expect("temp dir");

    let mut primeiro = test_vault_manager(&temp_dir.path().join("pessoal"));
    primeiro
        .init("senha-do-pessoal-longa".to_string())
        .expect("init");
    let session_a = primeiro.begin_sync().expect("sessao de A");

    let mut segundo = test_vault_manager(&temp_dir.path().join("trabalho"));
    segundo
        .init("senha-do-trabalho-longa".to_string())
        .expect("init");

    assert!(
        segundo.sync_cursor(&session_a).is_err(),
        "a sessao de A nao pode ler o cursor de B"
    );
    assert!(
        segundo
            .quarantine_files(&session_a, &["x".to_string()])
            .is_err(),
        "a sessao de A nao pode escrever no diario de B"
    );
    assert!(
        segundo.snapshot_for_compaction(&session_a).is_err(),
        "a sessao de A nao pode tirar snapshot de B"
    );
}

/// Reabrir o mesmo cofre gera sessao nova: a anterior nao vale mais.
#[test]
fn reopening_the_same_vault_invalidates_the_previous_session() {
    let temp_dir = tempdir().expect("temp dir");
    let storage = temp_dir.path().join("mesmo");
    let mut vault = test_vault_manager(&storage);
    vault.init("senha-super-longa".to_string()).expect("init");

    let antiga = vault.begin_sync().expect("sessao");
    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("unlock");

    assert!(
        vault.sync_cursor(&antiga).is_err(),
        "a sessao anterior ao relock nao pode valer"
    );
    let nova = vault.begin_sync().expect("sessao nova");
    assert!(vault.sync_cursor(&nova).is_ok());
}

/// Uma materializacao interrompida por queda e refeita no desbloqueio.
///
/// Sem isso, o dado que ja estava no cofre mas nao no diario era reemitido na
/// captura seguinte como edicao local com marca nova, vencendo edicoes
/// concorrentes dos outros aparelhos.
#[test]
fn an_interrupted_materialization_is_redone_on_unlock() {
    let temp_dir = tempdir().expect("temp dir");
    let storage = temp_dir.path().join("queda");
    let mut vault = test_vault_manager(&storage);
    vault.init("senha-super-longa".to_string()).expect("init");

    vault
        .note_save(Note {
            id: String::new(),
            title: "Antes da queda".to_string(),
            content: "conteudo".to_string(),
            color: NoteColor::Yellow,
            pinned: false,
            created_at: 0,
            updated_at: 0,
        })
        .expect("nota");

    // Simula a queda: o diario fica com a marca ligada, como estaria se o
    // processo tivesse morrido entre gravar o diario e reescrever o cofre.
    let mut store = vault.read_mutation_store().expect("diario");
    store.needs_materialize = true;
    vault.write_mutation_store(&store).expect("marcar");

    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("desbloqueio refaz a materializacao");

    let recovered = vault.read_mutation_store().expect("diario");
    assert!(
        !recovered.needs_materialize,
        "a marca precisa ser desligada apos refazer"
    );
    assert_eq!(
        vault.notes_list().expect("notas").len(),
        1,
        "a nota precisa sobreviver a recuperacao"
    );
}
