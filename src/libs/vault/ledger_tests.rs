//! Unlocking by Ledger, with a fake device in place of the USB.
//!
//! They cover the wrapper and the life cycle. What they do NOT cover: the real HID
//! transport and the behaviour of a physical Ledger.

use super::tests::test_vault_manager;
use super::*;
use crate::constants::LEDGER_FILE_NAME;
use crate::libs::ledger::fake::{FakeLedger, FAKE_ADDRESS};
use crate::libs::ledger::{address, sign_personal_message};
use crate::libs::models::{Note, NoteColor};
use tempfile::{tempdir, TempDir};

const PASSWORD: &str = "senha-mestre-longa";

fn open_vault(name: &str) -> (TempDir, VaultManager) {
    let temp_dir = tempdir().expect("temp dir");
    let mut vault = test_vault_manager(&temp_dir.path().join(name));
    vault.init(PASSWORD.to_string()).expect("init");
    vault
        .note_save(Note {
            id: String::new(),
            title: "Segredo".to_string(),
            content: "conteudo".to_string(),
            color: NoteColor::Yellow,
            pinned: false,
            created_at: 0,
            updated_at: 0,
        })
        .expect("note");
    (temp_dir, vault)
}

/// The same script as the facade: challenge, device, wrapper.
fn enable(vault: &mut VaultManager, ledger: &mut FakeLedger) -> Result<LedgerInfo> {
    let challenge = vault.ledger_begin_enable(PASSWORD)?;
    let address = address(ledger, &challenge.path)?;
    let signature = sign_personal_message(ledger, &challenge.path, &challenge.message)?;
    vault.ledger_enable(&challenge, &address, &signature)
}

fn unlock(vault: &mut VaultManager, ledger: &mut FakeLedger) -> Result<VaultStatus> {
    let challenge = vault.ledger_challenge()?;
    let signature = sign_personal_message(ledger, &challenge.path, &challenge.message)?;
    vault.unlock_with_ledger(&challenge, &signature)
}

fn assert_open_with_note(vault: &VaultManager) {
    assert!(!vault.status().expect("status").locked);
    assert_eq!(vault.notes_list().expect("notes").len(), 1);
}

#[test]
fn enabling_writes_ledger_bin_and_the_ledger_opens_the_vault() {
    let (_dir, mut vault) = open_vault("cofre-a");
    let mut ledger = FakeLedger::new(9);
    assert!(!vault.ledger_enabled());

    let info = enable(&mut vault, &mut ledger).expect("enable");
    assert_eq!(info.address, FAKE_ADDRESS);
    assert_eq!(info.path, "44'/60'/7777'/0/0");
    assert!(vault.ledger_enabled());
    assert_eq!(vault.ledger_info().expect("info"), Some(info));

    // The signed message binds the signature to THIS vault and to the drawn salt.
    let message = ledger.signed.last().expect("message").clone();
    assert!(message.is_ascii());
    assert!(message.contains("cofre-a"), "{message}");
    assert!(message.contains("NAO move fundos"));

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("open with the Ledger");
    assert_open_with_note(&vault);
    assert_eq!(
        ledger.signed.last(),
        Some(&message),
        "the challenge is stable"
    );
}

#[test]
fn the_password_still_opens_a_vault_with_ledger_enabled() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("enable");

    vault.lock();
    vault
        .unlock(PASSWORD.to_string())
        .expect("open with the password");
    assert_open_with_note(&vault);
    assert!(vault.ledger_enabled());
}

#[test]
fn enabling_requires_the_vault_open_and_the_right_password() {
    let (_dir, mut vault) = open_vault("cofre");
    assert!(vault.ledger_begin_enable("senha-errada-longa").is_err());

    let challenge = vault.ledger_begin_enable(PASSWORD).expect("challenge");
    // Locking and reopening in the middle of activation invalidates the old challenge.
    vault.lock();
    assert!(vault.ledger_begin_enable(PASSWORD).is_err());
    assert!(vault
        .ledger_enable(&challenge, FAKE_ADDRESS, &[9u8; 64])
        .is_err());
    vault.unlock(PASSWORD.to_string()).expect("reopen");
    assert!(vault
        .ledger_enable(&challenge, FAKE_ADDRESS, &[9u8; 64])
        .is_err());
    assert!(!vault.ledger_enabled());
}

#[test]
fn changing_the_password_keeps_the_ledger_working() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");
    let before = fs::read(vault.storage_path().join(LEDGER_FILE_NAME)).expect("ledger.bin");

    vault
        .change_master_password(PASSWORD.to_string(), "outra-senha-longa".to_string())
        .expect("password change");
    let after = fs::read(vault.storage_path().join(LEDGER_FILE_NAME)).expect("ledger.bin");
    assert_eq!(
        before, after,
        "changing the password does not touch ledger.bin"
    );

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("the Ledger opens after the change");
    assert_open_with_note(&vault);

    vault.lock();
    assert!(vault.unlock(PASSWORD.to_string()).is_err());
    vault
        .unlock("outra-senha-longa".to_string())
        .expect("the new password opens");
}

#[test]
fn disabling_removes_ledger_bin_and_keeps_the_password() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");

    vault.lock();
    assert!(vault.ledger_disable().is_err(), "locked cannot disable");
    vault.unlock(PASSWORD.to_string()).expect("open");
    vault.ledger_disable().expect("disable");

    assert!(!vault.ledger_enabled());
    assert!(!vault.storage_path().join(LEDGER_FILE_NAME).exists());
    assert_eq!(vault.ledger_info().expect("info"), None);

    vault.lock();
    assert!(vault.ledger_challenge().is_err());
    vault
        .unlock(PASSWORD.to_string())
        .expect("the password still opens");
}

#[test]
fn reenabling_draws_a_new_challenge_and_retires_the_old_signature() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");
    vault.ledger_disable().expect("disable");
    enable(&mut vault, &mut ledger).expect("re-enable");

    assert_eq!(ledger.signed.len(), 2);
    assert_ne!(ledger.signed[0], ledger.signed[1], "the salt must change");
}

#[test]
fn a_wrong_signature_is_refused() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("enable");
    vault.lock();

    // Another wallet: signs the same message with another key.
    let error = unlock(&mut vault, &mut FakeLedger::new(1)).expect_err("must refuse");
    assert!(error.to_string().contains("does not open the vault"));
    assert!(vault.status().expect("status").locked);
    assert!(vault.notes_list().is_err());
}

#[test]
fn a_refusal_on_the_device_leaves_the_vault_locked() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");
    vault.lock();

    ledger.sign_status = Some(0x6985);
    assert!(unlock(&mut vault, &mut ledger).is_err());
    assert!(vault.status().expect("status").locked);
}

#[test]
fn the_signature_of_one_vault_does_not_open_another() {
    let (_dir_a, mut vault_a) = open_vault("cofre-a");
    let (_dir_b, mut vault_b) = open_vault("cofre-b");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault_a, &mut ledger).expect("enable a");
    enable(&mut vault_b, &mut ledger).expect("enable b");
    assert_ne!(ledger.signed[0], ledger.signed[1]);

    // A's ledger.bin planted in B: same device, same fixed signature.
    fs::copy(
        vault_a.storage_path().join(LEDGER_FILE_NAME),
        vault_b.storage_path().join(LEDGER_FILE_NAME),
    )
    .expect("copy");
    vault_b.lock();
    assert!(unlock(&mut vault_b, &mut ledger).is_err());
    assert!(vault_b.status().expect("status").locked);
}

#[test]
fn a_tampered_ledger_bin_is_refused() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");
    vault.lock();

    let path = vault.storage_path().join(LEDGER_FILE_NAME);
    let original = fs::read(&path).expect("ledger.bin");
    let decoded: ledger::LedgerBin = decode_bin(&original, "ledger.bin").expect("bin");

    // Each clear field, one at a time: path, address, salt, date, nonce and
    // the wrapper itself.
    let mut tampered = Vec::new();
    let mut probe = decoded.clone();
    probe.path = "44'/60'/7777'/0/1".to_string();
    tampered.push(("caminho", probe));
    let mut probe = decoded.clone();
    probe.address = "0xffffffffffffffffffffffffffffffffffffffff".to_string();
    tampered.push(("endereco", probe));
    let mut probe = decoded.clone();
    probe.salt[0] ^= 1;
    tampered.push(("sal", probe));
    let mut probe = decoded.clone();
    probe.created_at += 1;
    tampered.push(("data", probe));
    let mut probe = decoded.clone();
    probe.wrapped_key.nonce[0] ^= 1;
    tampered.push(("nonce", probe));
    let mut probe = decoded.clone();
    probe.wrapped_key.ciphertext[0] ^= 1;
    tampered.push(("embrulho", probe));

    for (field, probe) in tampered {
        fs::write(&path, encode_bin(&probe).expect("bin")).expect("write");
        assert!(
            unlock(&mut vault, &mut ledger).is_err(),
            "accepted ledger.bin with a tampered {field}"
        );
        assert!(vault.status().expect("status").locked);
    }

    let mut probe = decoded.clone();
    probe.version = 2;
    fs::write(&path, encode_bin(&probe).expect("bin")).expect("write");
    assert!(vault.ledger_challenge().is_err(), "unknown version");

    fs::write(&path, &original[..original.len() / 2]).expect("write");
    assert!(unlock(&mut vault, &mut ledger).is_err(), "truncated file");

    // Intact again, it opens: the test above failed for the right reason.
    fs::write(&path, &original).expect("restore");
    unlock(&mut vault, &mut ledger).expect("the original ledger.bin opens");
    assert_open_with_note(&vault);
}

#[test]
fn ledger_bin_does_not_survive_a_new_master_key() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("enable");

    // Recreating the vault draws another master key: the old wrapper goes with it.
    vault.reset_all().expect("reset");
    assert!(!vault.ledger_enabled());
    vault.init(PASSWORD.to_string()).expect("init");
    assert!(!vault.ledger_enabled());
}

/// The obsolete-file cleanup of `persist` deleted `ledger.bin` on the
/// first save after enabling. It was the defect the real Ledger found.
#[test]
fn saving_the_vault_after_enabling_keeps_ledger_bin() {
    let (_dir, mut vault) = open_vault("cofre-persist");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("enable");

    vault
        .note_save(Note {
            id: String::new(),
            title: "Outra".to_string(),
            content: "salva depois de ativar".to_string(),
            color: NoteColor::Yellow,
            pinned: false,
            created_at: 0,
            updated_at: 0,
        })
        .expect("save after enabling");
    vault.persist().expect("persist");
    assert!(vault.ledger_enabled(), "ledger.bin survived persist");

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("open with the Ledger after saving");
}
