//! Vetores conhecidos do protocolo: caminho, APDUs e pacotes HID.

use zeroize::Zeroizing;

use super::apdu::{self, encode_path};
use super::fake::{FakeLedger, FAKE_ADDRESS};
use super::frame::{packets, Reassembler, PACKET_LEN};
use super::{address, sign_personal_message};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

const ETH_PATH: &str = "44'/60'/0'/0/0";
const ETH_PATH_HEX: &str = "058000002c8000003c800000000000000000000000";

#[test]
fn encodes_the_standard_ethereum_path() {
    assert_eq!(hex(&encode_path(ETH_PATH).unwrap()), ETH_PATH_HEX);
}

#[test]
fn encodes_the_reserved_vault_path_with_or_without_prefix() {
    let expected = "058000002c8000003c80001e610000000000000000";
    assert_eq!(hex(&encode_path("m/44'/60'/7777'/0/0").unwrap()), expected);
    assert_eq!(hex(&encode_path("44'/60'/7777'/0/0").unwrap()), expected);
}

#[test]
fn rejects_malformed_paths() {
    for path in [
        "",
        "m/",
        "44'/x/0",
        "44'//0",
        "+44/0",
        "2147483648/0",
        "44''/0",
    ] {
        assert!(encode_path(path).is_err(), "aceitou {path:?}");
    }
    assert!(encode_path("0/0/0/0/0/0/0/0/0/0/0").is_err());
}

#[test]
fn builds_the_get_address_apdu() {
    let apdu = apdu::get_address(ETH_PATH).unwrap();
    assert_eq!(hex(&apdu), format!("e002000015{ETH_PATH_HEX}"));
}

#[test]
fn builds_the_personal_sign_apdu() {
    let apdus = apdu::sign_personal_message(ETH_PATH, b"hello").unwrap();
    assert_eq!(apdus.len(), 1);
    assert_eq!(
        hex(&apdus[0]),
        format!("e00800001e{ETH_PATH_HEX}0000000568656c6c6f")
    );
}

#[test]
fn splits_a_long_message_across_apdus() {
    let message = vec![b'a'; 300];
    let apdus = apdu::sign_personal_message(ETH_PATH, &message).unwrap();

    // 150 no primeiro (25 de cabeçalho + 125 de mensagem), depois 150 e 25.
    let sizes: Vec<u8> = apdus.iter().map(|apdu| apdu[4]).collect();
    assert_eq!(sizes, [150, 150, 25]);
    let p1: Vec<u8> = apdus.iter().map(|apdu| apdu[2]).collect();
    assert_eq!(p1, [0x00, 0x80, 0x80]);
    assert_eq!(&apdus[0][26..30], &300u32.to_be_bytes());
}

#[test]
fn frames_a_short_apdu_in_one_padded_packet() {
    let apdu = apdu::get_address(ETH_PATH).unwrap();
    let framed = packets(&apdu).unwrap();
    assert_eq!(framed.len(), 1);

    let expected = format!("0101050000001ae002000015{ETH_PATH_HEX}");
    assert_eq!(hex(&framed[0][..expected.len() / 2]), expected);
    assert!(framed[0][expected.len() / 2..]
        .iter()
        .all(|byte| *byte == 0));
}

#[test]
fn frames_a_long_apdu_in_sequenced_packets() {
    let apdu: Vec<u8> = (0..100u8).collect();
    let framed = packets(&apdu).unwrap();
    assert_eq!(framed.len(), 2);

    // Primeiro: cabeçalho, tamanho total e 57 bytes; segundo: os 43 restantes.
    assert_eq!(hex(&framed[0][..7]), "01010500000064");
    assert_eq!(&framed[0][7..], &apdu[..57]);
    assert_eq!(hex(&framed[1][..5]), "0101050001");
    assert_eq!(&framed[1][5..48], &apdu[57..]);
    assert!(framed[1][48..].iter().all(|byte| *byte == 0));
}

#[test]
fn reassembles_a_response_and_ignores_foreign_packets() {
    let response: Vec<u8> = (0..67u8).collect();
    let framed = packets(&response).unwrap();
    assert_eq!(framed.len(), 2);

    let mut reassembler = Reassembler::default();
    let mut foreign = [0u8; PACKET_LEN];
    foreign[..5].copy_from_slice(&[0x02, 0x02, 0x05, 0x00, 0x00]);
    assert!(reassembler.push(&foreign).is_none());
    assert!(!reassembler.started());
    // Fora de ordem: o segundo pacote antes do primeiro não conta.
    assert!(reassembler.push(&framed[1]).is_none());

    assert!(reassembler.push(&framed[0]).is_none());
    assert!(reassembler.started());
    let complete = reassembler.push(&framed[1]).expect("resposta completa");
    assert_eq!(*complete, response);
}

#[test]
fn translates_status_words_without_leaking_the_body() {
    let ok = apdu::payload(Zeroizing::new(vec![1, 2, 0x90, 0x00])).unwrap();
    assert_eq!(*ok, [1, 2]);

    let cases = [
        (0x6985u16, "recusada"),
        (0x5515, "bloqueado"),
        (0x6d00, "app Ethereum"),
        (0x6a80, "0x6a80"),
    ];
    for (status, expected) in cases {
        let mut response = vec![0xAB, 0xCD];
        response.extend_from_slice(&status.to_be_bytes());
        let error = apdu::payload(Zeroizing::new(response))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.to_lowercase().contains("abcd"));
    }
    assert!(apdu::payload(Zeroizing::new(vec![0x90])).is_err());
}

#[test]
fn signs_and_reads_the_address_through_a_transport() {
    let mut ledger = FakeLedger::new(7);
    assert_eq!(address(&mut ledger, ETH_PATH).unwrap(), FAKE_ADDRESS);

    let long = "x".repeat(200);
    let signature = sign_personal_message(&mut ledger, ETH_PATH, &long).unwrap();
    assert_eq!(*signature, [7u8; 64]);
    assert_eq!(ledger.signed, [long]);
}

#[test]
fn a_refusal_on_the_device_becomes_an_error() {
    let mut ledger = FakeLedger::new(7);
    ledger.sign_status = Some(0x6985);
    let error = sign_personal_message(&mut ledger, ETH_PATH, "oi").unwrap_err();
    assert!(error.to_string().contains("recusada"));
}
