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
