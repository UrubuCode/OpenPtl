use crate::libs::models::*;
use bincode::config::standard;

// Estes índices são o formato em disco. Se uma asserção aqui falhar, todo cofre
// já gravado deixa de decodificar. Não "conserte" a falha mudando o índice
// esperado: preserve a ordem do enum e acrescente variante nova no fim.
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

/// `Debug` nao pode vazar senha nem chave privada.
///
/// O derivado imprimia os dois. Bastava alguem acrescentar um `{:?}` num
/// diagnostico para o segredo sair por ali, sem aparecer na revisao.
#[test]
fn debug_output_never_contains_secrets() {
    let profile = ConnectionProfile {
        id: "id-1".to_string(),
        name: "srv".to_string(),
        host: "127.0.0.1".to_string(),
        port: 22,
        username: "root".to_string(),
        password: Some("SENHA-SECRETA".to_string()),
        private_key: Some("-----BEGIN OPENSSH PRIVATE KEY-----".to_string()),
        keychain_id: None,
        remote_path: None,
        protocols: vec![ConnectionProtocol::Ssh],
    };

    let saida = format!("{:?}", profile);
    assert!(!saida.contains("SENHA-SECRETA"), "a senha vazou: {saida}");
    assert!(!saida.contains("PRIVATE KEY"), "a chave vazou: {saida}");
    assert!(
        saida.contains("srv"),
        "o que nao e segredo precisa aparecer"
    );
    assert!(saida.contains("<oculto>"));

    let entry = KeychainEntry {
        id: "id-2".to_string(),
        name: "chave".to_string(),
        password: Some("OUTRA-SENHA".to_string()),
        private_key: Some("MATERIAL".to_string()),
        ..KeychainEntry::default()
    };
    let saida = format!("{:?}", entry);
    assert!(!saida.contains("OUTRA-SENHA"));
    assert!(!saida.contains("MATERIAL"));
}
