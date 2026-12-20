//! Per-vault synchronization destination: default, persistence and format.

use super::tests::test_vault_manager;
use super::*;
use crate::constants::SYNC_TARGET_FILE_NAME;
use crate::libs::models::{Note, NoteColor, SyncDestination, SyncTarget, SyncTargetBinPayload};
use tempfile::tempdir;

const PASSWORD: &str = "senha-mestre-longa";

fn github(repository: &str) -> SyncTarget {
    SyncTarget {
        destination: SyncDestination::GitHub,
        repository: Some(repository.to_string()),
    }
}

#[test]
fn a_vault_without_the_file_syncs_to_the_drive() {
    let dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&dir.path().join("padrao"));
    vault.init(PASSWORD.to_string()).expect("init");

    assert_eq!(
        vault.sync_target().expect("destination"),
        SyncTarget::default()
    );
    assert_eq!(
        SyncTarget::default().destination,
        SyncDestination::Drive,
        "vaults from before the choice stay on Drive"
    );
    assert!(!vault.sync_needs_seed().expect("seeding"));
    assert!(!dir
        .path()
        .join("padrao")
        .join(SYNC_TARGET_FILE_NAME)
        .exists());
}

#[test]
fn the_choice_survives_locking_and_saving() {
    let dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&dir.path().join("github"));
    vault.init(PASSWORD.to_string()).expect("init");

    vault
        .set_sync_target(github("  dona/openptl-vault "))
        .expect("choice");
    // A vault write cleans up .bin files that it does not recognize.
    vault
        .note_save(Note {
            id: String::new(),
            title: "nota".to_string(),
            content: String::new(),
            color: NoteColor::Yellow,
            pinned: false,
            created_at: 0,
            updated_at: 0,
        })
        .expect("note");
    vault.lock();
    vault.unlock(PASSWORD.to_string()).expect("unlock");

    assert_eq!(
        vault.sync_target().expect("destination"),
        github("dona/openptl-vault")
    );
}

#[test]
fn changing_the_destination_asks_for_a_seed_once() {
    let dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&dir.path().join("troca"));
    vault.init(PASSWORD.to_string()).expect("init");

    vault.set_sync_target(SyncTarget::default()).expect("same");
    assert!(
        !vault.sync_needs_seed().expect("seeding"),
        "confirming the current destination is not a swap"
    );

    vault.set_sync_target(github("dona/cofre")).expect("swap");
    assert!(vault.sync_needs_seed().expect("seeding"));

    vault.mark_sync_seeded().expect("seeded");
    vault
        .set_sync_target(github("dona/cofre"))
        .expect("repeated");
    assert!(!vault.sync_needs_seed().expect("seeding"));
}

#[test]
fn the_choice_cannot_be_changed_while_locked() {
    let dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&dir.path().join("trancado"));
    vault.init(PASSWORD.to_string()).expect("init");
    vault.lock();

    assert!(vault.set_sync_target(github("dona/cofre")).is_err());
}

/// The format is positional: the order of the variants and of the fields is the file.
#[test]
fn the_binary_layout_is_pinned() {
    assert_eq!(encode_bin(&SyncDestination::Drive).expect("drive"), vec![0]);
    assert_eq!(
        encode_bin(&SyncDestination::GitHub).expect("github"),
        vec![1]
    );

    let payload = SyncTargetBinPayload {
        version: 1,
        target: github("a/b"),
        needs_seed: true,
    };
    assert_eq!(
        encode_bin(&payload).expect("payload"),
        vec![1, 1, 1, 3, b'a', b'/', b'b', 1]
    );
}
