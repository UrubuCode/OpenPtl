//! Geração de par de chaves SSH, dentro do aplicativo.
//!
//! A chave nasce aqui e vai direto para o cofre: nunca passa por arquivo
//! temporário nem pela área de transferência. Era o caminho do gerador antigo,
//! que chamava `ssh-keygen` e lia o arquivo de volta — a chave privada ficava
//! em claro no disco entre uma coisa e outra.

use anyhow::{anyhow, Result};
// O RNG vem do proprio `ssh-key`: o `rand` do projeto esta numa versao de
// `rand_core` anterior, e os traits nao se encontram.
// O RNG vem do proprio `ssh-key`, como a doc dele indica: o `rand` do projeto
// esta numa versao de `rand_core` anterior, e os traits nao se encontram.
use russh::keys::ssh_key::{private::RsaKeypair, Algorithm, EcdsaCurve, LineEnding, PrivateKey};
use ssh_key::getrandom::SysRng;
use ssh_key::rand_core::UnwrapErr;

use crate::libs::models::SecretString;

/// Os algoritmos que o gerador oferece.
///
/// Ed25519 primeiro de propósito: é o padrão recomendado hoje, tem chave curta
/// e é o que o OpenSSH gera sem pedir tamanho. RSA fica para servidor antigo
/// que ainda não aceita Ed25519.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgorithm {
    Ed25519,
    Rsa4096,
    Rsa2048,
    EcdsaP521,
}

impl KeyAlgorithm {
    /// O nome que vem da interface.
    pub fn from_label(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ed25519" => Some(Self::Ed25519),
            "rsa4096" | "rsa 4096" => Some(Self::Rsa4096),
            "rsa2048" | "rsa 2048" => Some(Self::Rsa2048),
            "ecdsa521" | "ecdsa p-521" | "ecdsa" => Some(Self::EcdsaP521),
            _ => None,
        }
    }
}

/// Um par recém-gerado.
pub struct GeneratedKey {
    pub private_key: SecretString,
    /// A pública é só pública: vai em claro, para colar no servidor.
    pub public_key: String,
    pub fingerprint: String,
}

/// Gera um par e, se houver frase secreta, já o entrega cifrado.
pub fn generate(
    algorithm: KeyAlgorithm,
    comment: &str,
    passphrase: Option<&str>,
) -> Result<GeneratedKey> {
    let mut rng = UnwrapErr(SysRng);

    let mut key = match algorithm {
        KeyAlgorithm::Ed25519 => PrivateKey::random(&mut rng, Algorithm::Ed25519)
            .map_err(|error| anyhow!("Falha ao gerar chave Ed25519: {}", error))?,
        KeyAlgorithm::EcdsaP521 => PrivateKey::random(
            &mut rng,
            Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP521,
            },
        )
        .map_err(|error| anyhow!("Falha ao gerar chave ECDSA: {}", error))?,
        KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => {
            let bits = if matches!(algorithm, KeyAlgorithm::Rsa4096) {
                4096
            } else {
                2048
            };
            let pair = RsaKeypair::random(&mut rng, bits)
                .map_err(|error| anyhow!("Falha ao gerar chave RSA: {}", error))?;
            PrivateKey::from(pair)
        }
    };

    let comment = comment.trim();
    if !comment.is_empty() {
        key.set_comment(comment);
    }

    // A frase secreta é aplicada ANTES de serializar: a chave em claro nunca
    // vira texto.
    let encrypted;
    let key = match passphrase.map(str::trim).filter(|value| !value.is_empty()) {
        Some(phrase) => {
            encrypted = key
                .encrypt(&mut rng, phrase.as_bytes())
                .map_err(|error| anyhow!("Falha ao cifrar a chave gerada: {}", error))?;
            &encrypted
        }
        None => &key,
    };

    let private_key = key
        .to_openssh(LineEnding::LF)
        .map_err(|error| anyhow!("Falha ao codificar a chave privada: {}", error))?
        .to_string();

    let public = key.public_key();

    Ok(GeneratedKey {
        private_key: SecretString::from(private_key),
        public_key: public
            .to_openssh()
            .map_err(|error| anyhow!("Falha ao codificar a chave publica: {}", error))?,
        fingerprint: public.fingerprint(Default::default()).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::decode_secret_key;

    #[test]
    fn ed25519_round_trips_through_the_decoder() {
        let gerada = generate(KeyAlgorithm::Ed25519, "openptl", None).expect("gerar");

        assert!(gerada
            .private_key
            .expose()
            .starts_with("-----BEGIN OPENSSH"));
        assert!(gerada.public_key.starts_with("ssh-ed25519 "));
        assert!(gerada.fingerprint.starts_with("SHA256:"));

        // O que importa de verdade: a chave gerada abre pelo mesmo caminho que
        // a autenticacao usa.
        decode_secret_key(gerada.private_key.expose(), None).expect("decodificar");
    }

    /// Com frase secreta, a chave so abre com ela.
    #[test]
    fn a_passphrase_actually_protects_the_key() {
        let gerada =
            generate(KeyAlgorithm::Ed25519, "openptl", Some("frase-secreta")).expect("gerar");

        assert!(
            decode_secret_key(gerada.private_key.expose(), None).is_err(),
            "chave cifrada nao pode abrir sem a frase"
        );
        decode_secret_key(gerada.private_key.expose(), Some("frase-secreta"))
            .expect("abre com a frase certa");
    }

    /// Duas geracoes nunca dao a mesma chave.
    #[test]
    fn two_keys_are_never_the_same() {
        let uma = generate(KeyAlgorithm::Ed25519, "a", None).expect("gerar");
        let outra = generate(KeyAlgorithm::Ed25519, "a", None).expect("gerar");
        assert_ne!(uma.public_key, outra.public_key);
    }

    #[test]
    fn labels_from_the_interface_map_to_algorithms() {
        assert_eq!(
            KeyAlgorithm::from_label("ed25519"),
            Some(KeyAlgorithm::Ed25519)
        );
        assert_eq!(
            KeyAlgorithm::from_label("RSA 4096"),
            Some(KeyAlgorithm::Rsa4096)
        );
        assert_eq!(
            KeyAlgorithm::from_label("ECDSA P-521"),
            Some(KeyAlgorithm::EcdsaP521)
        );
        assert_eq!(KeyAlgorithm::from_label("dsa"), None);
    }

    /// O comentario vai junto, porque e ele que identifica a chave no servidor.
    #[test]
    fn the_comment_travels_with_the_public_key() {
        let gerada = generate(KeyAlgorithm::Ed25519, "dani@openptl", None).expect("gerar");
        assert!(
            gerada.public_key.trim_end().ends_with("dani@openptl"),
            "{}",
            gerada.public_key
        );
    }
}
