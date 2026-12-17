//! Desbloqueio por Ledger, com um aparelho de mentira no lugar do USB.
//!
//! Cobrem o embrulho e o ciclo de vida. O que NÃO cobrem: o transporte HID de
//! verdade e o comportamento de um Ledger físico.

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

/// O mesmo roteiro da fachada: desafio, aparelho, embrulho.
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
    assert_eq!(vault.notes_list().expect("notas").len(), 1);
}

#[test]
fn enabling_writes_ledger_bin_and_the_ledger_opens_the_vault() {
    let (_dir, mut vault) = open_vault("cofre-a");
    let mut ledger = FakeLedger::new(9);
    assert!(!vault.ledger_enabled());

    let info = enable(&mut vault, &mut ledger).expect("ativar");
    assert_eq!(info.address, FAKE_ADDRESS);
    assert_eq!(info.path, "44'/60'/7777'/0/0");
    assert!(vault.ledger_enabled());
    assert_eq!(vault.ledger_info().expect("info"), Some(info));

    // A mensagem assinada amarra a assinatura a ESTE cofre e ao sal sorteado.
    let message = ledger.signed.last().expect("mensagem").clone();
    assert!(message.is_ascii());
    assert!(message.contains("cofre-a"), "{message}");
    assert!(message.contains("NAO move fundos"));

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("abrir pelo Ledger");
    assert_open_with_note(&vault);
    assert_eq!(ledger.signed.last(), Some(&message), "o desafio é estável");
}

#[test]
fn the_password_still_opens_a_vault_with_ledger_enabled() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("ativar");

    vault.lock();
    vault
        .unlock(PASSWORD.to_string())
        .expect("abrir pela senha");
    assert_open_with_note(&vault);
    assert!(vault.ledger_enabled());
}

#[test]
fn enabling_requires_the_vault_open_and_the_right_password() {
    let (_dir, mut vault) = open_vault("cofre");
    assert!(vault.ledger_begin_enable("senha-errada-longa").is_err());

    let challenge = vault.ledger_begin_enable(PASSWORD).expect("desafio");
    // Trancar e reabrir no meio da ativação invalida o desafio antigo.
    vault.lock();
    assert!(vault.ledger_begin_enable(PASSWORD).is_err());
    assert!(vault
        .ledger_enable(&challenge, FAKE_ADDRESS, &[9u8; 64])
        .is_err());
    vault.unlock(PASSWORD.to_string()).expect("reabrir");
    assert!(vault
        .ledger_enable(&challenge, FAKE_ADDRESS, &[9u8; 64])
        .is_err());
    assert!(!vault.ledger_enabled());
}

#[test]
fn changing_the_password_keeps_the_ledger_working() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");
    let before = fs::read(vault.storage_path().join(LEDGER_FILE_NAME)).expect("ledger.bin");

    vault
        .change_master_password(PASSWORD.to_string(), "outra-senha-longa".to_string())
        .expect("troca de senha");
    let after = fs::read(vault.storage_path().join(LEDGER_FILE_NAME)).expect("ledger.bin");
    assert_eq!(before, after, "a troca de senha nao toca o ledger.bin");

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("Ledger abre depois da troca");
    assert_open_with_note(&vault);

    vault.lock();
    assert!(vault.unlock(PASSWORD.to_string()).is_err());
    vault
        .unlock("outra-senha-longa".to_string())
        .expect("senha nova abre");
}

#[test]
fn disabling_removes_ledger_bin_and_keeps_the_password() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");

    vault.lock();
    assert!(vault.ledger_disable().is_err(), "trancado nao desativa");
    vault.unlock(PASSWORD.to_string()).expect("abrir");
    vault.ledger_disable().expect("desativar");

    assert!(!vault.ledger_enabled());
    assert!(!vault.storage_path().join(LEDGER_FILE_NAME).exists());
    assert_eq!(vault.ledger_info().expect("info"), None);

    vault.lock();
    assert!(vault.ledger_challenge().is_err());
    vault
        .unlock(PASSWORD.to_string())
        .expect("a senha continua abrindo");
}

#[test]
fn reenabling_draws_a_new_challenge_and_retires_the_old_signature() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");
    vault.ledger_disable().expect("desativar");
    enable(&mut vault, &mut ledger).expect("reativar");

    assert_eq!(ledger.signed.len(), 2);
    assert_ne!(ledger.signed[0], ledger.signed[1], "o sal precisa mudar");
}

#[test]
fn a_wrong_signature_is_refused() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("ativar");
    vault.lock();

    // Outra carteira: assina a mesma mensagem com outra chave.
    let error = unlock(&mut vault, &mut FakeLedger::new(1)).expect_err("deve recusar");
    assert!(error.to_string().contains("não abre o cofre"));
    assert!(vault.status().expect("status").locked);
    assert!(vault.notes_list().is_err());
}

#[test]
fn a_refusal_on_the_device_leaves_the_vault_locked() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");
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
    enable(&mut vault_a, &mut ledger).expect("ativar a");
    enable(&mut vault_b, &mut ledger).expect("ativar b");
    assert_ne!(ledger.signed[0], ledger.signed[1]);

    // O ledger.bin de A plantado em B: mesmo aparelho, mesma assinatura fixa.
    fs::copy(
        vault_a.storage_path().join(LEDGER_FILE_NAME),
        vault_b.storage_path().join(LEDGER_FILE_NAME),
    )
    .expect("copiar");
    vault_b.lock();
    assert!(unlock(&mut vault_b, &mut ledger).is_err());
    assert!(vault_b.status().expect("status").locked);
}

#[test]
fn a_tampered_ledger_bin_is_refused() {
    let (_dir, mut vault) = open_vault("cofre");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");
    vault.lock();

    let path = vault.storage_path().join(LEDGER_FILE_NAME);
    let original = fs::read(&path).expect("ledger.bin");
    let decoded: ledger::LedgerBin = decode_bin(&original, "ledger.bin").expect("bin");

    // Cada campo em claro, um por vez: caminho, endereço, sal, data, nonce e
    // o próprio embrulho.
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
        fs::write(&path, encode_bin(&probe).expect("bin")).expect("gravar");
        assert!(
            unlock(&mut vault, &mut ledger).is_err(),
            "aceitou ledger.bin com {field} adulterado"
        );
        assert!(vault.status().expect("status").locked);
    }

    let mut probe = decoded.clone();
    probe.version = 2;
    fs::write(&path, encode_bin(&probe).expect("bin")).expect("gravar");
    assert!(vault.ledger_challenge().is_err(), "versao desconhecida");

    fs::write(&path, &original[..original.len() / 2]).expect("gravar");
    assert!(unlock(&mut vault, &mut ledger).is_err(), "arquivo truncado");

    // Intacto de novo, abre: o teste acima falhava pelo motivo certo.
    fs::write(&path, &original).expect("restaurar");
    unlock(&mut vault, &mut ledger).expect("ledger.bin original abre");
    assert_open_with_note(&vault);
}

#[test]
fn ledger_bin_does_not_survive_a_new_master_key() {
    let (_dir, mut vault) = open_vault("cofre");
    enable(&mut vault, &mut FakeLedger::new(9)).expect("ativar");

    // Recriar o cofre sorteia outra chave mestra: o embrulho antigo sai junto.
    vault.reset_all().expect("reset");
    assert!(!vault.ledger_enabled());
    vault.init(PASSWORD.to_string()).expect("init");
    assert!(!vault.ledger_enabled());
}

/// A limpeza de arquivos obsoletos do `persist` apagava o `ledger.bin` no
/// primeiro salvamento depois de ativar. Foi o defeito que o Ledger real achou.
#[test]
fn saving_the_vault_after_enabling_keeps_ledger_bin() {
    let (_dir, mut vault) = open_vault("cofre-persist");
    let mut ledger = FakeLedger::new(9);
    enable(&mut vault, &mut ledger).expect("ativar");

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
        .expect("salvar depois de ativar");
    vault.persist().expect("persist");
    assert!(vault.ledger_enabled(), "o ledger.bin sobreviveu ao persist");

    vault.lock();
    unlock(&mut vault, &mut ledger).expect("abrir pelo Ledger depois de salvar");
}
