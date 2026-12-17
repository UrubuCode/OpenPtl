//! Testes das primitivas criptográficas do cofre: AAD, embrulho da chave
//! mestra e separação de domínio por subchave.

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
        password: Some("secret".to_string()),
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
        "o nonce derivado do conteudo revelava arquivos iguais"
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

/// O AAD é o que impede trocar um arquivo por outro do mesmo cofre: antes, o
/// conteúdo era aceito e ainda rebatizado com o id do nome do arquivo.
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
        "troca de id",
    );
    assert!(decrypted.is_err(), "arquivo aceito sob outro id");

    let other_vault = decrypt_bin_payload::<String>(
        &encrypted,
        &key,
        &file_aad("vault-b", "host", "id-um"),
        "troca de cofre",
    );
    assert!(other_vault.is_err(), "arquivo aceito em outro cofre");
}

/// Desembrulhar a chave mestra É a verificação da senha.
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

/// Baixar o custo do KDF no cabeçalho invalida o embrulho em vez de baratear o
/// ataque de dicionário de quem controla a pasta do Drive.
#[test]
fn tampering_with_kdf_params_breaks_the_wrapper() {
    // Parâmetros explícitos: em modo de teste `recommended()` devolve o perfil
    // barato, e usá-lo aqui faria o "enfraquecido" ser igual ao original.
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

/// Parametros fora dos limites sao recusados nos DOIS sentidos.
///
/// Em teste o piso e menor, para a suite nao pagar 256 MiB por `init`, entao
/// o caso de piso usa um valor abaixo ate do piso de teste. O teto vale igual
/// em teste e em producao: um cabecalho pedindo gigabytes derruba o aplicativo.
#[test]
fn rejects_kdf_params_outside_the_accepted_range() {
    let fraco = KdfParams {
        m_cost: 1,
        t_cost: 0,
        p_cost: 1,
        salt: [0u8; 16],
    };
    assert!(fraco.enforce_bounds().is_err(), "piso precisa ser aplicado");

    let absurdo = KdfParams {
        m_cost: 4 * 1024 * 1024,
        t_cost: 3,
        p_cost: 1,
        salt: [0u8; 16],
    };
    assert!(
        absurdo.enforce_bounds().is_err(),
        "4 GiB e negacao de servico, nao endurecimento"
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

/// Cada domínio recebe uma subchave distinta: nenhuma chave cifra dois tipos de
/// coisa.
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

/// A gravação atômica não deixa o arquivo pela metade nem lixo para trás.
#[test]
fn an_atomic_write_replaces_the_file_whole() {
    let temp = tempfile::tempdir().expect("temp");
    let path = temp.path().join("sub").join("dado.bin");

    write_atomic(&path, b"primeiro").expect("primeira gravacao");
    assert_eq!(std::fs::read(&path).expect("ler"), b"primeiro");

    write_atomic(&path, b"segundo conteudo maior").expect("segunda gravacao");
    assert_eq!(
        std::fs::read(&path).expect("ler"),
        b"segundo conteudo maior"
    );

    // Nenhum temporário sobrevive à gravação bem-sucedida.
    let sobras: Vec<_> = std::fs::read_dir(path.parent().expect("pai"))
        .expect("listar")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(sobras.is_empty(), "sobraram temporarios: {:?}", sobras);
}

/// O mesmo "ç" chega composto (U+00E7) num sistema e decomposto (c + U+0327)
/// noutro. Sem NFC, o cofre criado num aparelho não abriria no outro.
#[test]
fn composed_and_decomposed_passwords_derive_the_same_key() {
    let kdf = KdfParams::recommended([9u8; 16]);
    let composed = derive_wrapping_key("cora\u{e7}\u{e3}o-de-le\u{e3}o", &kdf).expect("kdf");
    let decomposed =
        derive_wrapping_key("corac\u{327}a\u{303}o-de-lea\u{303}o", &kdf).expect("kdf");
    assert_eq!(*composed, *decomposed);
}

/// O cabecalho de um cofre nao desembrulha em outro.
///
/// Sem o `vault_id` no AAD, trocar `openptl.bin` entre dois cofres do mesmo
/// usuario era aceito pelo AEAD: so os parametros do KDF estavam amarrados.
#[test]
fn a_header_does_not_unwrap_under_another_vault() {
    let kdf = KdfParams::recommended([7u8; 16]);
    let master = [42u8; 32];
    let wrapping = derive_wrapping_key("senha-correta-longa", &kdf).expect("kdf");
    let wrapped = wrap_master_key(&wrapping, &master, "cofre-a", &kdf).expect("wrap");

    assert!(unwrap_master_key(&wrapping, &wrapped, "cofre-a", &kdf).is_ok());
    assert!(
        unwrap_master_key(&wrapping, &wrapped, "cofre-b", &kdf).is_err(),
        "o cabecalho de um cofre nao pode abrir em outro"
    );
}

/// O nome do lote nao carrega relogio, e e estavel entre retentativas.
///
/// O `mutation_id` e UUIDv7 e traz o milissegundo da edicao local, inclusive
/// offline -- mais do que o `createdTime` do Drive revelaria.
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
        "o id com timestamp nao pode aparecer no nome"
    );
    assert_eq!(nome, batch.file_name(), "precisa ser estavel");
}

/// Objetos remotos de tamanhos muito diferentes ocupam a mesma faixa.
///
/// Sem preenchimento, o tamanho do arquivo conta o que ele e: "editei um campo"
/// tem alguns bytes e "guardei uma chave privada" tem alguns milhares.
#[test]
fn remote_objects_are_padded_into_bands() {
    let key = [5u8; 32];
    let aad = remote_aad("cofre-x", RemoteObjectKind::Batch);

    let curto = encrypt_remote_blob(&"a".to_string(), &key, &aad).expect("cifra");
    let longo = encrypt_remote_blob(&"b".repeat(2000), &key, &aad).expect("cifra");

    assert_eq!(
        curto.len(),
        longo.len(),
        "tamanhos distintos precisam cair na mesma faixa"
    );

    // E o conteudo continua indo e voltando inteiro.
    let voltou: String = decrypt_remote_blob(&longo, &key, &aad).expect("decifra");
    assert_eq!(voltou.len(), 2000);
}
