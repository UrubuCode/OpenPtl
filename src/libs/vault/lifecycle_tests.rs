//! Life cycle tests: master password rotation and hygiene when locking.

use super::tests::test_vault_manager;
use super::*;
use crate::libs::models::{Note, NoteColor};
use tempfile::tempdir;

/// The critical defect the audit found: changing the password re-encrypted only part
/// of the vault, left notes, journal and known_hosts stuck on the old key — which
/// no longer existed — and even returned an error with the disk already rekeyed.
///
/// With the master key wrapped, changing the password touches 32 bytes in the header and
/// no data file. This test exists so that this never regresses.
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
        .expect("the password change must not fail");

    // Close and reopen with the new password: that is where the defect showed up.
    vault.lock();
    vault
        .unlock("senha-nova-longa".to_string())
        .expect("must open with the new password");

    let notes = vault.notes_list().expect("notes readable after the swap");
    assert_eq!(notes.len(), 1, "the note vanished on the password change");
    assert_eq!(notes[0].id, note.id);

    let hosts = vault
        .read_known_hosts_store()
        .expect("known_hosts readable");
    assert!(
        hosts.contains("example.com"),
        "known_hosts was lost on the password change"
    );

    // The journal must remain readable, otherwise every later persist fails.
    let session = vault
        .begin_sync()
        .expect("the journal must survive the password change");
    vault
        .sync_cursor(&session)
        .expect("the cursor must survive the password change");

    assert!(
        vault.unlock("senha-antiga-longa".to_string()).is_err() || {
            vault.lock();
            vault.unlock("senha-antiga-longa".to_string()).is_err()
        },
        "the old password should no longer open"
    );
}

/// Locking removes the clear known_hosts from disk, which is the complete inventory of
/// servers.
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
        "the server inventory stayed in the clear on disk after locking"
    );
}

/// Locking drops the session: a round in flight writes nothing more.
#[test]
fn locking_invalidates_an_open_sync_session() {
    let temp_dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&temp_dir.path().join("sessao"));
    vault.init("senha-super-longa".to_string()).expect("init");

    let session = vault.begin_sync().expect("session");
    assert!(vault.sync_cursor(&session).is_ok());
    assert!(!session.cancel.is_cancelled());

    vault.lock();

    assert!(
        session.cancel.is_cancelled(),
        "locking must cancel the round in flight"
    );
    assert!(
        vault
            .quarantine_files(&session, &["x".to_string()])
            .is_err(),
        "an expired session must not write to the journal"
    );
}

/// The case that motivated it all: vault A's session cannot write to vault B.
///
/// Before, switching vaults in the middle of a round materialized A's batches
/// inside B and uploaded B's queue to A's folder, encrypted with A's key.
#[test]
fn a_session_from_one_vault_cannot_write_to_another() {
    let temp_dir = tempdir().expect("temp dir");

    let mut primeiro = test_vault_manager(&temp_dir.path().join("pessoal"));
    primeiro
        .init("senha-do-pessoal-longa".to_string())
        .expect("init");
    let session_a = primeiro.begin_sync().expect("A's session");

    let mut segundo = test_vault_manager(&temp_dir.path().join("trabalho"));
    segundo
        .init("senha-do-trabalho-longa".to_string())
        .expect("init");

    assert!(
        segundo.sync_cursor(&session_a).is_err(),
        "A's session must not read B's cursor"
    );
    assert!(
        segundo
            .quarantine_files(&session_a, &["x".to_string()])
            .is_err(),
        "A's session must not write to B's journal"
    );
    assert!(
        segundo.snapshot_for_compaction(&session_a).is_err(),
        "A's session must not take a snapshot of B"
    );
}

/// Reopening the same vault creates a new session: the previous one is no longer valid.
#[test]
fn reopening_the_same_vault_invalidates_the_previous_session() {
    let temp_dir = tempdir().expect("temp dir");
    let storage = temp_dir.path().join("mesmo");
    let mut vault = test_vault_manager(&storage);
    vault.init("senha-super-longa".to_string()).expect("init");

    let antiga = vault.begin_sync().expect("session");
    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("unlock");

    assert!(
        vault.sync_cursor(&antiga).is_err(),
        "the session from before the relock must not be valid"
    );
    let nova = vault.begin_sync().expect("new session");
    assert!(vault.sync_cursor(&nova).is_ok());
}

/// A materialization interrupted by a crash is redone on unlock.
///
/// Without that, data that was already in the vault but not in the journal was re-emitted on the
/// next capture as a local edit with a new stamp, beating concurrent
/// edits from the other devices.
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
        .expect("note");

    // Simulates the crash: the journal keeps the mark on, as it would be if the
    // process had died between writing the journal and rewriting the vault.
    let mut store = vault.read_mutation_store().expect("journal");
    store.needs_materialize = true;
    vault.write_mutation_store(&store).expect("mark");

    vault.lock();
    vault
        .unlock("senha-super-longa".to_string())
        .expect("unlock redoes the materialization");

    let recovered = vault.read_mutation_store().expect("journal");
    assert!(
        !recovered.needs_materialize,
        "the mark must be switched off after redoing"
    );
    assert_eq!(
        vault.notes_list().expect("notes").len(),
        1,
        "the note must survive the recovery"
    );
}
