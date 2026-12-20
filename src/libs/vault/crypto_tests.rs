//! Tests of the vault's cryptographic primitives: AAD, master key
//! wrapping and domain separation by subkey.

use super::*;
use crate::libs::models::ConnectionProtocol;

#[test]
pub(super) fn should_encrypt_and_decrypt_record() {
    let profile = ConnectionProfile {
        id: "6ec2a7db-c0af-4435-b38c-228f0cc9ec31".to_string(),
        name: "srv".to_string(),
        host: "127.0.0.1".to_string(),
        port: 22,
        username: "root".to_string(),
        password: Some("secret".into()),
        private_key: None,
        keychain_id: None,
        remote_path: Some("/".to_string()),
        protocols: vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp],
    };

    let key = [9u8; 32];
    let aad = file_aad("vault-a", "host", &profile.id);
    let encrypted = encrypt_bin_payload(&profile, &key, &aad, 1_700_000_000).expect("encrypt");
    let decrypted: ConnectionProfile =
        decrypt_bin_payload(&encrypted, &key, &aad, "decrypt test").expect("decrypt");
    assert_eq!(decrypted.host, "127.0.0.1");
}

#[test]
fn the_same_content_never_reuses_a_nonce() {
    let key = [3u8; 32];
    let aad = file_aad("vault-a", "test", "");
    let value = "conteudo identico".to_string();

    let first = encrypt_bin_payload(&value, &key, &aad, 1_700_000_000).expect("encrypt");
    let second = encrypt_bin_payload(&value, &key, &aad, 1_700_000_000).expect("encrypt");

    assert_ne!(
        first.nonce, second.nonce,
        "the nonce derived from the content revealed identical files"
    );
    assert_ne!(first.ciphertext, second.ciphertext);
}

#[test]
pub(super) fn should_fail_on_wrong_key() {
    let value = ManifestBinPayload {
        version: 1,
        hosts: BTreeSet::new(),
        keychain: BTreeSet::new(),
    };

    let aad = file_aad("vault-a", "manifest.bin", "");
    let encrypted = encrypt_bin_payload(&value, &[1u8; 32], &aad, 1_700_000_000).expect("encrypt");

    let decrypted = decrypt_bin_payload::<ManifestBinPayload>(&encrypted, &[2u8; 32], &aad, "x");
    assert!(decrypted.is_err());
}

/// The AAD is what prevents swapping one file for another of the same vault: before, the
/// content was accepted and even relabelled with the id from the file name.
#[test]
fn a_record_file_does_not_decrypt_under_another_id() {
    let value = "conteudo".to_string();
    let key = [5u8; 32];

    let encrypted = encrypt_bin_payload(
        &value,
        &key,
        &file_aad("vault-a", "host", "id-um"),
        1_700_000_000,
    )
    .expect("encrypt");

    let decrypted = decrypt_bin_payload::<String>(
        &encrypted,
        &key,
        &file_aad("vault-a", "host", "id-dois"),
        "id swap",
    );
    assert!(decrypted.is_err(), "file accepted under another id");

    let other_vault = decrypt_bin_payload::<String>(
        &encrypted,
        &key,
        &file_aad("vault-b", "host", "id-um"),
        "vault swap",
    );
    assert!(other_vault.is_err(), "file accepted in another vault");
}

/// Unwrapping the master key IS the password check.
#[test]
fn the_master_key_only_unwraps_with_the_right_password() {
    let kdf = KdfParams::recommended([7u8; 16]);
    let master = [42u8; 32];

    let right = derive_wrapping_key("senha-correta-longa", &kdf).expect("kdf");
    let wrapped = wrap_master_key(&right, &master, "cofre-x", &kdf).expect("wrap");

    let recovered = unwrap_master_key(&right, &wrapped, "cofre-x", &kdf).expect("unwrap");
    assert_eq!(*recovered, master);

    let wrong = derive_wrapping_key("senha-errada-longa", &kdf).expect("kdf");
    assert!(unwrap_master_key(&wrong, &wrapped, "cofre-x", &kdf).is_err());
}

/// Lowering the KDF cost in the header invalidates the wrapper instead of making the
/// dictionary attack cheaper for whoever controls the Drive folder.
#[test]
fn tampering_with_kdf_params_breaks_the_wrapper() {
    // Explicit parameters: in test mode `recommended()` returns the cheap
    // profile, and using it here would make the "weakened" one equal to the original.
    let kdf = KdfParams {
        m_cost: 32,
        t_cost: 2,
        p_cost: 1,
        salt: [7u8; 16],
    };
    let master = [42u8; 32];
    let wrapping = derive_wrapping_key("senha-correta-longa", &kdf).expect("kdf");
    let wrapped = wrap_master_key(&wrapping, &master, "cofre-x", &kdf).expect("wrap");

    let weakened = KdfParams {
        m_cost: 8,
        ..kdf.clone()
    };
    assert!(unwrap_master_key(&wrapping, &wrapped, "cofre-x", &weakened).is_err());
}

/// Parameters outside the limits are refused in BOTH directions.
///
/// In tests the floor is lower, so the suite does not pay 256 MiB per `init`, so
/// the floor case uses a value below even the test floor. The ceiling applies equally
/// in tests and in production: a header asking for gigabytes takes the application down.
#[test]
fn rejects_kdf_params_outside_the_accepted_range() {
    let fraco = KdfParams {
        m_cost: 1,
        t_cost: 0,
        p_cost: 1,
        salt: [0u8; 16],
    };
    assert!(
        fraco.enforce_bounds().is_err(),
        "the floor must be enforced"
    );

    let absurdo = KdfParams {
        m_cost: 4 * 1024 * 1024,
        t_cost: 3,
        p_cost: 1,
        salt: [0u8; 16],
    };
    assert!(
        absurdo.enforce_bounds().is_err(),
        "4 GiB is denial of service, not hardening"
    );

    let lanes_demais = KdfParams {
        m_cost: 64 * 1024,
        t_cost: 3,
        p_cost: 999,
        salt: [0u8; 16],
    };
    assert!(lanes_demais.enforce_bounds().is_err());

    assert!(KdfParams::recommended([1u8; 16]).enforce_bounds().is_ok());
}

/// Each domain gets a distinct subkey: no key encrypts two kinds of
/// thing.
#[test]
fn each_domain_gets_its_own_subkey() {
    let master = [11u8; 32];
    let local = subkey(&master, KeyDomain::LocalFile);
    let journal = subkey(&master, KeyDomain::Journal);
    let remote = subkey(&master, KeyDomain::RemoteObject);

    assert_ne!(*local, *journal);
    assert_ne!(*local, *remote);
    assert_ne!(*journal, *remote);
    assert_ne!(*local, master);
}

/// Atomic writing leaves neither a half-written file nor garbage behind.
#[test]
fn an_atomic_write_replaces_the_file_whole() {
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sub").join("dado.bin");

    write_atomic(&path, b"primeiro").expect("first write");
    assert_eq!(std::fs::read(&path).expect("read"), b"primeiro");

    write_atomic(&path, b"segundo conteudo maior").expect("second write");
    assert_eq!(
        std::fs::read(&path).expect("read"),
        b"segundo conteudo maior"
    );

    // No temporary survives a successful write.
    let sobras: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
        .expect("list")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(sobras.is_empty(), "temporaries left behind: {:?}", sobras);
}

/// The same "ç" arrives composed (U+00E7) on one system and decomposed (c + U+0327)
/// on another. Without NFC, a vault created on one device would not open on the other.
#[test]
fn composed_and_decomposed_passwords_derive_the_same_key() {
    let kdf = KdfParams::recommended([9u8; 16]);
    let composed = derive_wrapping_key("cora\u{e7}\u{e3}o-de-le\u{e3}o", &kdf).expect("kdf");
    let decomposed =
        derive_wrapping_key("corac\u{327}a\u{303}o-de-lea\u{303}o", &kdf).expect("kdf");
    assert_eq!(*composed, *decomposed);
}

/// One vault's header does not unwrap in another.
///
/// Without the `vault_id` in the AAD, swapping `openptl.bin` between two vaults of the same
/// user was accepted by the AEAD: only the KDF parameters were bound.
#[test]
fn a_header_does_not_unwrap_under_another_vault() {
    let kdf = KdfParams::recommended([7u8; 16]);
    let master = [42u8; 32];
    let wrapping = derive_wrapping_key("senha-correta-longa", &kdf).expect("kdf");
    let wrapped = wrap_master_key(&wrapping, &master, "cofre-a", &kdf).expect("wrap");

    assert!(unwrap_master_key(&wrapping, &wrapped, "cofre-a", &kdf).is_ok());
    assert!(
        unwrap_master_key(&wrapping, &wrapped, "cofre-b", &kdf).is_err(),
        "one vault's header must not open in another"
    );
}

/// The batch name carries no clock, and is stable across retries.
///
/// The `mutation_id` is a UUIDv7 and carries the millisecond of the local edit, even
/// offline -- more than Drive's `createdTime` would reveal.
#[test]
fn a_batch_file_name_carries_no_clock() {
    use crate::libs::mutations::{MutationBatch, VersionVector};

    let batch = MutationBatch::new(
        uuid::Uuid::now_v7(),
        crate::libs::mutations::Stamp::new(Default::default(), uuid::Uuid::now_v7()),
        None,
        Vec::new(),
        "cofre-x",
        1,
        [0u8; 32],
        VersionVector::new(),
    );

    let nome = batch.file_name();
    assert!(nome.ends_with(".bin"));
    assert!(
        !nome.contains(&batch.mutation_id.to_string()),
        "the id with a timestamp must not appear in the name"
    );
    assert_eq!(nome, batch.file_name(), "must be stable");
}

/// Remote objects of very different sizes occupy the same band.
///
/// Without padding, the file size says what it is: "edited a field"
/// is a few bytes and "stored a private key" is a few thousand.
#[test]
fn remote_objects_are_padded_into_bands() {
    let key = [5u8; 32];
    let aad = remote_aad("cofre-x", RemoteObjectKind::Batch);

    let curto = encrypt_remote_blob(&"a".to_string(), &key, &aad).expect("encrypt");
    let longo = encrypt_remote_blob(&"b".repeat(2000), &key, &aad).expect("encrypt");

    assert_eq!(
        curto.len(),
        longo.len(),
        "distinct sizes must fall in the same band"
    );

    // And the content still comes back whole.
    let voltou: String = decrypt_remote_blob(&longo, &key, &aad).expect("decrypt");
    assert_eq!(voltou.len(), 2000);
}
