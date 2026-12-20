use crate::libs::models::*;
use bincode::config::standard;

// These indices are the on-disk format. If an assertion here fails, every vault
// already written stops decoding. Do not "fix" the failure by changing the
// expected index: preserve the enum's order and add the new variant at the end.
#[test]
fn connection_protocol_bincode_indices_are_stable() {
    let cases = [
        (ConnectionProtocol::Ssh, 0u8),
        (ConnectionProtocol::Sftp, 1),
    ];
    for (variant, idx) in cases {
        let bytes = bincode::serde::encode_to_vec(variant.clone(), standard()).unwrap();
        assert_eq!(
            bytes,
            vec![idx],
            "ConnectionProtocol index drifted for {:?}",
            variant
        );

        let (decoded, _): (ConnectionProtocol, _) =
            bincode::serde::decode_from_slice(&[idx], standard()).unwrap();
        assert_eq!(decoded, variant);
    }
}

#[test]
fn normalize_drops_duplicates_and_keeps_order() {
    let mut profile = ConnectionProfile {
        protocols: vec![
            ConnectionProtocol::Sftp,
            ConnectionProtocol::Ssh,
            ConnectionProtocol::Sftp,
        ],
        ..ConnectionProfile::default()
    };
    profile.normalize_protocols();
    assert_eq!(
        profile.protocols,
        vec![ConnectionProtocol::Sftp, ConnectionProtocol::Ssh]
    );
}

#[test]
fn normalize_empty_profile_falls_back_to_ssh_sftp() {
    let mut profile = ConnectionProfile {
        protocols: Vec::new(),
        ..ConnectionProfile::default()
    };
    profile.normalize_protocols();
    assert_eq!(
        profile.protocols,
        vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp]
    );
}

/// `Debug` must not leak the password or the private key.
///
/// The derived one printed both. All it took was someone adding a `{:?}` to a
/// diagnostic for the secret to leak that way, without showing up in review.
#[test]
fn debug_output_never_contains_secrets() {
    let profile = ConnectionProfile {
        id: "id-1".to_string(),
        name: "srv".to_string(),
        host: "127.0.0.1".to_string(),
        port: 22,
        username: "root".to_string(),
        password: Some("SENHA-SECRETA".into()),
        private_key: Some("-----BEGIN OPENSSH PRIVATE KEY-----".into()),
        keychain_id: None,
        remote_path: None,
        protocols: vec![ConnectionProtocol::Ssh],
    };

    let saida = format!("{:?}", profile);
    assert!(
        !saida.contains("SENHA-SECRETA"),
        "the password leaked: {saida}"
    );
    assert!(!saida.contains("PRIVATE KEY"), "the key leaked: {saida}");
    assert!(saida.contains("srv"), "what is not secret must show up");
    assert!(saida.contains("<hidden>"));

    let entry = KeychainEntry {
        id: "id-2".to_string(),
        name: "chave".to_string(),
        password: Some("OUTRA-SENHA".into()),
        private_key: Some("MATERIAL".into()),
        ..KeychainEntry::default()
    };
    let saida = format!("{:?}", entry);
    assert!(!saida.contains("OUTRA-SENHA"));
    assert!(!saida.contains("MATERIAL"));
}
