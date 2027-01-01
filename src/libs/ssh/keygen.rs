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
/// key and is what OpenSSH generates without asking for a size. The rest exist
/// because a server decides what it accepts and the person has to be able to
/// answer it: RSA for old servers, ECDSA where a policy names a NIST curve,
/// and ML-DSA for whoever wants a post-quantum signature.
///
/// **RSA 1024 and ML-DSA carry a cost worth knowing.** 1024 bits is broken and
/// modern servers refuse it; it is here because some appliance still asks for
/// it and refusing to generate one only means the person makes it elsewhere,
/// outside the vault. ML-DSA is a composite draft: OpenSSH does not accept
/// `ssh-mldsa44-ed25519` yet, so such a key works against almost nothing
/// today. The caption under each choice is where that is said, and it is the
/// reason the caption exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgorithm {
    Ed25519,
    EcdsaP256,
    EcdsaP384,
    EcdsaP521,
    Rsa1024,
    Rsa2048,
    Rsa3072,
    Rsa4096,
    MlDsa44Ed25519,
    MlDsa87P384,
}

impl KeyAlgorithm {
    /// The name that comes from the interface.
    ///
    /// The bare family names stay accepted, each pointing at the size this
    /// application would pick: they are what the older screens sent.
    pub fn from_label(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ed25519" => Some(Self::Ed25519),
            "ecdsa256" | "ecdsa p-256" => Some(Self::EcdsaP256),
            "ecdsa384" | "ecdsa p-384" => Some(Self::EcdsaP384),
            "ecdsa521" | "ecdsa p-521" | "ecdsa" => Some(Self::EcdsaP521),
            "rsa1024" | "rsa 1024" => Some(Self::Rsa1024),
            "rsa2048" | "rsa 2048" => Some(Self::Rsa2048),
            "rsa3072" | "rsa 3072" => Some(Self::Rsa3072),
            "rsa4096" | "rsa 4096" | "rsa" => Some(Self::Rsa4096),
            "mldsa44" | "ml-dsa-44" => Some(Self::MlDsa44Ed25519),
            "mldsa87" | "ml-dsa-87" | "mldsa" => Some(Self::MlDsa87P384),
            _ => None,
        }
    }

    /// The RSA size, for the only family that has one.
    fn rsa_bits(self) -> Option<usize> {
        match self {
            Self::Rsa1024 => Some(1024),
            Self::Rsa2048 => Some(2048),
            Self::Rsa3072 => Some(3072),
            Self::Rsa4096 => Some(4096),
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

    // RSA first: it is the one family where the size is a parameter rather
    // than a different algorithm.
    let mut key = if let Some(bits) = algorithm.rsa_bits() {
        let pair = RsaKeypair::random(&mut rng, bits)
            .map_err(|error| anyhow!("Failed to generate the RSA key: {}", error))?;
        PrivateKey::from(pair)
    } else {
        let named = match algorithm {
            KeyAlgorithm::Ed25519 => Algorithm::Ed25519,
            KeyAlgorithm::EcdsaP256 => Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP256,
            },
            KeyAlgorithm::EcdsaP384 => Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP384,
            },
            KeyAlgorithm::EcdsaP521 => Algorithm::Ecdsa {
                curve: EcdsaCurve::NistP521,
            },
            KeyAlgorithm::MlDsa44Ed25519 => Algorithm::MlDsa44Ed25519,
            KeyAlgorithm::MlDsa87P384 => Algorithm::MlDsa87P384,
            // Every RSA size went through `rsa_bits` above.
            KeyAlgorithm::Rsa1024
            | KeyAlgorithm::Rsa2048
            | KeyAlgorithm::Rsa3072
            | KeyAlgorithm::Rsa4096 => unreachable!("RSA is handled by its size"),
        };
        PrivateKey::random(&mut rng, named)
            .map_err(|error| anyhow!("Failed to generate the key: {}", error))?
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
