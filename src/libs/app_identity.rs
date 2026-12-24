//! The key that says which application is on the other end of a channel.
//!
//! # Why a key and not a name
//!
//! The channel is a named pipe, or a socket with mode 0600. Any program of
//! this user can open it, and anything a program says about itself there is
//! unprovable — a hostile one would send the name and the icon of the real
//! bridge. The AI channel until now asked for a name and believed it.
//!
//! So the bridge holds a P-256 key pair, and the hello carries the public
//! half. Holding the public key is not enough: the application sends a
//! fresh nonce and the bridge signs it, so a key copied out of a log or a
//! screenshot proves nothing without the private half.
//!
//! P-256 because `browser_channel.rs` already uses that curve. Two curves
//! would mean two code paths for the same question.
//!
//! # What this proves, and what it does not
//!
//! Continuity, not identity: "this is the same party you paired with". The
//! private key sits where another process of the same user can read it —
//! the system keychain, which is the best this operating system offers, and
//! still not a vault. That is exactly why opening a connection is confirmed
//! in the window however many scopes an application holds.

use anyhow::{anyhow, Context, Result};
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::SecretKey;
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::Zeroizing;

/// Bytes the nonce has. 32 is the usual floor for something that must never
/// repeat across the life of a key.
pub const NONCE_BYTES: usize = 32;

/// What the signature actually covers.
///
/// The nonce alone would be a signature over an opaque blob, which another
/// protocol using the same key could be tricked into producing. Prefixing
/// the purpose makes a signature from this handshake useless anywhere else.
const PURPOSE: &[u8] = b"openptl-app-identity-v1\n";

/// A bridge's own key pair.
pub struct Identity {
    secret: SecretKey,
}

impl Identity {
    /// A new key pair, from the operating system's randomness.
    ///
    /// Drawn by filling bytes rather than through the curve crate's own
    /// `random`, for the same reason `browser_channel.rs` does it this way:
    /// the crates disagree on which version of `rand` they speak, and bytes
    /// are a vocabulary both of them have.
    pub fn fresh() -> Self {
        loop {
            let mut bytes = Zeroizing::new([0u8; 32]);
            OsRng.fill_bytes(bytes.as_mut());
            // Fails only for zero or out of the curve's order: draws again.
            if let Ok(secret) = SecretKey::from_slice(bytes.as_ref()) {
                return Identity { secret };
            }
        }
    }

    /// Reads a key pair back from what [`Identity::secret_hex`] returned.
    pub fn from_secret_hex(text: &str) -> Result<Self> {
        let bytes = Zeroizing::new(unhex(text).context("the stored key is not hex")?);
        let secret = SecretKey::from_slice(&bytes)
            .map_err(|_| anyhow!("the stored key is not a P-256 key"))?;
        Ok(Identity { secret })
    }

    /// The private half, to put in the system keychain. Never sent.
    pub fn secret_hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex(&self.secret.to_bytes()))
    }

    /// The public half, in hex. This IS the application's id.
    pub fn public_hex(&self) -> String {
        hex(self.secret.public_key().to_sec1_point(false).as_bytes())
    }

    /// Signs a challenge from the application.
    pub fn prove(&self, nonce: &[u8]) -> String {
        let signature: Signature = SigningKey::from(&self.secret).sign(&covered(nonce));
        hex(signature.to_der().as_bytes())
    }
}

/// Checks a bridge's answer to the nonce we sent it.
///
/// Returns false for anything malformed, with no distinction between "not a
/// key", "not a signature" and "wrong signature": to whoever is probing,
/// they are all the same answer.
pub fn proves(public_hex: &str, nonce: &[u8], signature_hex: &str) -> bool {
    let (Ok(key_bytes), Ok(signature_bytes)) = (unhex(public_hex), unhex(signature_hex)) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_sec1_bytes(&key_bytes) else {
        return false;
    };
    let Ok(signature) = Signature::from_der(&signature_bytes) else {
        return false;
    };
    key.verify(&covered(nonce), &signature).is_ok()
}

/// A nonce for one handshake. Never reused, never derived from anything.
pub fn nonce() -> Vec<u8> {
    let mut bytes = vec![0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn covered(nonce: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(PURPOSE.len() + nonce.len());
    message.extend_from_slice(PURPOSE);
    message.extend_from_slice(nonce);
    message
}

/// Lowercase hex, never shortened: a shortened key invites comparing the
/// first characters, which is exactly what an attacker would match.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn unhex(text: &str) -> Result<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err(anyhow!("odd number of hex digits"));
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).map_err(|_| anyhow!("not a hex digit")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_proves_the_key_it_claims() {
        let identity = Identity::fresh();
        let nonce = nonce();
        let proof = identity.prove(&nonce);
        assert!(proves(&identity.public_hex(), &nonce, &proof));
    }

    /// The whole reason for the challenge: knowing the public key, which is
    /// shown in the window and written to `apps.bin`, must not be enough.
    #[test]
    fn knowing_the_public_key_is_not_enough() {
        let real = Identity::fresh();
        let impostor = Identity::fresh();
        let nonce = nonce();
        let proof = impostor.prove(&nonce);
        assert!(
            !proves(&real.public_hex(), &nonce, &proof),
            "another key's signature was accepted",
        );
    }

    /// A proof from an earlier handshake must not open a later one.
    #[test]
    fn a_proof_does_not_travel_between_handshakes() {
        let identity = Identity::fresh();
        let first = nonce();
        let proof = identity.prove(&first);
        let second = nonce();
        assert_ne!(first, second, "two nonces came out the same");
        assert!(!proves(&identity.public_hex(), &second, &proof));
    }

    #[test]
    fn a_key_survives_the_keychain_round_trip() {
        let identity = Identity::fresh();
        let stored = identity.secret_hex();
        let read = Identity::from_secret_hex(&stored).expect("read back");
        assert_eq!(read.public_hex(), identity.public_hex());
    }

    #[test]
    fn rubbish_is_refused_without_a_panic() {
        let nonce = nonce();
        assert!(!proves("", &nonce, ""));
        assert!(!proves("zz", &nonce, "zz"));
        assert!(!proves("abcd", &nonce, "abcd"));
        assert!(Identity::from_secret_hex("nonsense").is_err());
    }

    /// A signature made for this handshake must not be reusable as one for
    /// anything else that signs with the same key.
    #[test]
    fn the_signature_is_bound_to_its_purpose() {
        let identity = Identity::fresh();
        let nonce = nonce();
        let bare: Signature = SigningKey::from(&identity.secret).sign(&nonce);
        assert!(!proves(
            &identity.public_hex(),
            &nonce,
            &hex(bare.to_der().as_bytes()),
        ));
    }
}
