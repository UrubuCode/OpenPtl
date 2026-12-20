//! Generating an SSH key pair, inside the application.
//!
//! The key is born here and goes straight to the vault: it never passes through
//! a temporary file or through the clipboard. That was the path of the old
//! generator, which called `ssh-keygen` and read the file back — the private
//! key sat in the clear on disk between one step and the other.

use anyhow::{anyhow, Result};
// The RNG comes from `ssh-key` itself: the project's `rand` is on an older
// version of `rand_core`, and the traits do not meet.
// The RNG comes from `ssh-key` itself, as its docs indicate: the project's
// `rand` is on an older version of `rand_core`, and the traits do not meet.
use russh::keys::ssh_key::{private::RsaKeypair, Algorithm, EcdsaCurve, LineEnding, PrivateKey};
use ssh_key::getrandom::SysRng;
use ssh_key::rand_core::UnwrapErr;

use crate::libs::models::SecretString;

/// The algorithms the generator offers.
///
/// Ed25519 first on purpose: it is the recommended default today, has a short
/// key and is what OpenSSH generates without asking for a size. RSA is left for
/// old servers that do not accept Ed25519 yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgorithm {
    Ed25519,
    Rsa4096,
    Rsa2048,
    EcdsaP521,
}

impl KeyAlgorithm {
    /// The name that comes from the interface.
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

/// A freshly generated pair.
pub struct GeneratedKey {
    pub private_key: SecretString,
    /// The public half is only public: it goes in the clear, to be pasted on the server.
    pub public_key: String,
    pub fingerprint: String,
}

/// Generates a pair and, if there is a passphrase, hands it over already encrypted.
pub fn generate(
    algorithm: KeyAlgorithm,
    comment: &str,
    passphrase: Option<&str>,
) -> Result<GeneratedKey> {
    let mut rng = UnwrapErr(SysRng);

    let mut key = match algorithm {
        KeyAlgorithm::Ed25519 => PrivateKey::random(&mut rng, Algorithm::Ed25519)
            .map_err(|error| anyhow!("Failed to generate the Ed25519 key: {}", error))?,
        KeyAlgorithm::EcdsaP521 => PrivateKey::random(
            &mut rng,
            Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP521,
            },
        )
        .map_err(|error| anyhow!("Failed to generate the ECDSA key: {}", error))?,
        KeyAlgorithm::Rsa4096 | KeyAlgorithm::Rsa2048 => {
            let bits = if matches!(algorithm, KeyAlgorithm::Rsa4096) {
                4096
            } else {
                2048
            };
            let pair = RsaKeypair::random(&mut rng, bits)
                .map_err(|error| anyhow!("Failed to generate the RSA key: {}", error))?;
            PrivateKey::from(pair)
        }
    };

    let comment = comment.trim();
    if !comment.is_empty() {
        key.set_comment(comment);
    }

    // The passphrase is applied BEFORE serializing: the key in the clear never
    // becomes text.
    let encrypted;
    let key = match passphrase.map(str::trim).filter(|value| !value.is_empty()) {
        Some(phrase) => {
            encrypted = key
                .encrypt(&mut rng, phrase.as_bytes())
                .map_err(|error| anyhow!("Failed to encrypt the generated key: {}", error))?;
            &encrypted
        }
        None => &key,
    };

    let private_key = key
        .to_openssh(LineEnding::LF)
        .map_err(|error| anyhow!("Failed to encode the private key: {}", error))?
        .to_string();

    let public = key.public_key();

    Ok(GeneratedKey {
        private_key: SecretString::from(private_key),
        public_key: public
            .to_openssh()
            .map_err(|error| anyhow!("Failed to encode the public key: {}", error))?,
        fingerprint: public.fingerprint(Default::default()).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::decode_secret_key;

    #[test]
    fn ed25519_round_trips_through_the_decoder() {
        let generated = generate(KeyAlgorithm::Ed25519, "openptl", None).expect("generate");

        assert!(generated
            .private_key
            .expose()
            .starts_with("-----BEGIN OPENSSH"));
        assert!(generated.public_key.starts_with("ssh-ed25519 "));
        assert!(generated.fingerprint.starts_with("SHA256:"));

        // What really matters: the generated key opens through the same path the
        // authentication uses.
        decode_secret_key(generated.private_key.expose(), None).expect("decode");
    }

    /// With a passphrase, the key only opens with it.
    #[test]
    fn a_passphrase_actually_protects_the_key() {
        let generated =
            generate(KeyAlgorithm::Ed25519, "openptl", Some("frase-secreta")).expect("generate");

        assert!(
            decode_secret_key(generated.private_key.expose(), None).is_err(),
            "an encrypted key cannot open without the passphrase"
        );
        decode_secret_key(generated.private_key.expose(), Some("frase-secreta"))
            .expect("opens with the right passphrase");
    }

    /// Two generations never give the same key.
    #[test]
    fn two_keys_are_never_the_same() {
        let first = generate(KeyAlgorithm::Ed25519, "a", None).expect("generate");
        let second = generate(KeyAlgorithm::Ed25519, "a", None).expect("generate");
        assert_ne!(first.public_key, second.public_key);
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

    /// The comment goes along, because it is what identifies the key on the server.
    #[test]
    fn the_comment_travels_with_the_public_key() {
        let generated = generate(KeyAlgorithm::Ed25519, "dani@openptl", None).expect("generate");
        assert!(
            generated.public_key.trim_end().ends_with("dani@openptl"),
            "{}",
            generated.public_key
        );
    }
}
