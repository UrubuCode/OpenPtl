//! Encrypted channel between the extension and the application.
//!
//! The bridge in the middle is only a relay, and its manifest sits in an
//! area that any program of the user can write. That is why it is not
//! trusted: it sees only encrypted frames.
//!
//! Each side has a permanent P-256 key, exchanged at pairing, and generates
//! another per connection. The connection key mixes the four crossings, along the
//! lines of the KK pattern of the Noise family:
//!
//! - permanent with permanent and with ephemeral: only whoever was paired gets to the
//!   same key, in both directions;
//! - ephemeral with ephemeral: discovering the permanent key later does not open what
//!   already went by, and a frame of one connection is no use on another.
//!
//! P-256 and AES-GCM because they are what the browser offers without a library.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, Result};
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const CHANNEL_LABEL: &[u8] = b"openptl/v1/channel";
const COMMIT_LABEL: &[u8] = b"openptl/v1/pairing/commitment";
const CODE_LABEL: &[u8] = b"openptl/v1/pairing/code";
/// Uncompressed point, as WebCrypto exports it.
pub const PUBLIC_KEY_LEN: usize = 65;

pub type PublicBytes = [u8; PUBLIC_KEY_LEN];

pub fn new_key() -> SecretKey {
    loop {
        let mut bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        // Fails only for zero or out of the curve's order: draws again.
        if let Ok(key) = SecretKey::from_slice(bytes.as_ref()) {
            return key;
        }
    }
}

pub fn public_bytes(key: &SecretKey) -> PublicBytes {
    let point = key.public_key().to_sec1_point(false);
    let mut out = [0u8; PUBLIC_KEY_LEN];
    out.copy_from_slice(point.as_bytes());
    out
}

/// One connection. A counter per direction serves as a nonce and refuses repetition,
/// omission and reordering.
pub struct Channel {
    open: Aes256Gcm,
    seal: Aes256Gcm,
    received: u64,
    sent: u64,
}

impl Channel {
    /// Application side. Also returns the ephemeral key to send back.
    pub fn accept(
        app: &SecretKey,
        extension: &PublicBytes,
        extension_once: &PublicBytes,
    ) -> Result<(Self, PublicBytes)> {
        let once = new_key();
        let keys = mix(
            [app, &once],
            [extension, extension_once],
            &[
                extension,
                &public_bytes(app),
                extension_once,
                &public_bytes(&once),
            ],
        )?;
        let channel = Self {
            open: keys.from_extension,
            seal: keys.from_app,
            received: 0,
            sent: 0,
        };
        Ok((channel, public_bytes(&once)))
    }

    pub fn open(&mut self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let plain = self
            .open
            .decrypt(&nonce(self.received), sealed)
            .map_err(|_| anyhow!("Invalid frame on the browser channel"))?;
        self.received += 1;
        Ok(Zeroizing::new(plain))
    }

    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let sealed = self
            .seal
            .encrypt(&nonce(self.sent), plain)
            .map_err(|_| anyhow!("Failed to encrypt for the browser"))?;
        self.sent += 1;
        Ok(sealed)
    }
}

struct Keys {
    from_extension: Aes256Gcm,
    from_app: Aes256Gcm,
}

/// `ours` and `theirs` in the order [permanent, ephemeral]. The result is the same on
/// both sides because each crossing enters at a fixed position.
fn mix(ours: [&SecretKey; 2], theirs: [&PublicBytes; 2], transcript: &[&[u8]]) -> Result<Keys> {
    let parse = |bytes: &PublicBytes| {
        PublicKey::from_sec1_bytes(bytes).map_err(|_| anyhow!("Invalid public key"))
    };
    let [their_static, their_once] = [parse(theirs[0])?, parse(theirs[1])?];
    let [our_static, our_once] = ours;

    let mut secret = Zeroizing::new(Vec::with_capacity(4 * 32));
    for (private, public) in [
        (our_once, &their_once),
        (our_static, &their_once),
        (our_once, &their_static),
        (our_static, &their_static),
    ] {
        let shared = diffie_hellman(private.to_nonzero_scalar(), public.as_affine());
        secret.extend_from_slice(shared.raw_secret_bytes());
    }

    let hkdf = Hkdf::<Sha256>::new(Some(&digest(CHANNEL_LABEL, transcript)), &secret);
    let derive = |info: &[u8]| -> Result<Aes256Gcm> {
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf.expand(info, key.as_mut())
            .map_err(|_| anyhow!("Failed to derive the channel key"))?;
        Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| anyhow!("Invalid channel key"))
    };
    Ok(Keys {
        from_extension: derive(b"extension")?,
        from_app: derive(b"application")?,
    })
}

fn nonce(counter: u64) -> Nonce<aes_gcm::aead::consts::U12> {
    let mut bytes = [0u8; 12];
    bytes[4..].copy_from_slice(&counter.to_be_bytes());
    bytes.into()
}

/// All the parts have a fixed size, so concatenating is not ambiguous.
fn digest(label: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(label);
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// What the extension sends before knowing the application's key and number.
///
/// Without this step, a program in the middle would choose its own key AFTER
/// seeing the others, trying until the code matched on both screens.
pub fn commitment(extension: &PublicBytes, salt: &[u8; 32]) -> [u8; 32] {
    digest(COMMIT_LABEL, &[extension, salt])
}

/// Six digits that the extension shows and the user types into the application.
pub fn pairing_code(
    extension: &PublicBytes,
    salt: &[u8; 32],
    app: &PublicBytes,
    challenge: &[u8; 32],
) -> String {
    let hash = digest(CODE_LABEL, &[extension, salt, app, challenge]);
    let mut head = [0u8; 8];
    head.copy_from_slice(&hash[..8]);
    format!("{:06}", u64::from_be_bytes(head) % 1_000_000)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The extension side, for the tests here and those of the facade.
    pub fn connect(
        extension: &SecretKey,
        once: &SecretKey,
        app: &PublicBytes,
        app_once: &PublicBytes,
    ) -> Channel {
        let parts: [&[u8]; 4] = [&public_bytes(extension), app, &public_bytes(once), app_once];
        // Seen from this side, the two middle crossings swap places.
        let parse = |bytes: &PublicBytes| PublicKey::from_sec1_bytes(bytes).expect("key");
        let mut secret = Vec::new();
        for (private, public) in [
            (once, app_once),
            (once, app),
            (extension, app_once),
            (extension, app),
        ] {
            let point = parse(public);
            let shared = diffie_hellman(private.to_nonzero_scalar(), point.as_affine());
            secret.extend_from_slice(shared.raw_secret_bytes());
        }
        let hkdf = Hkdf::<Sha256>::new(Some(&digest(CHANNEL_LABEL, &parts)), &secret);
        let derive = |info: &[u8]| {
            let mut key = [0u8; 32];
            hkdf.expand(info, &mut key).expect("derive");
            Aes256Gcm::new_from_slice(&key).expect("key")
        };
        Channel {
            open: derive(b"application"),
            seal: derive(b"extension"),
            received: 0,
            sent: 0,
        }
    }

    fn pair() -> (Channel, Channel) {
        let (app, extension, once) = (new_key(), new_key(), new_key());
        let (ours, app_once) =
            Channel::accept(&app, &public_bytes(&extension), &public_bytes(&once)).expect("app");
        let theirs = connect(&extension, &once, &public_bytes(&app), &app_once);
        (ours, theirs)
    }

    #[test]
    fn both_sides_understand_each_other() {
        let (mut app, mut extension) = pair();
        for text in ["um", "dois", "três"] {
            let sealed = extension.seal(text.as_bytes()).expect("seal");
            assert_eq!(app.open(&sealed).expect("open").as_slice(), text.as_bytes());
            let sealed = app.seal(text.as_bytes()).expect("seal");
            assert_eq!(
                extension.open(&sealed).expect("open").as_slice(),
                text.as_bytes()
            );
        }
    }

    #[test]
    fn repeated_reflected_altered_and_foreign_frames_are_refused() {
        let (mut app, mut extension) = pair();
        let first = extension.seal(b"um").expect("seal");
        let second = extension.seal(b"dois").expect("seal");
        assert!(app.open(&second).is_err(), "fora de ordem");
        app.open(&first).expect("open");
        assert!(app.open(&first).is_err(), "repetido");

        let ours = app.seal(b"resposta").expect("seal");
        assert!(app.open(&ours).is_err(), "refletido");

        let mut altered = second.clone();
        altered[0] ^= 1;
        assert!(app.open(&altered).is_err(), "alterado");

        let (mut other, _) = pair();
        assert!(other.open(&first).is_err(), "from another connection");
    }

    #[test]
    fn an_impostor_on_either_side_gets_a_different_key() {
        let (app, extension, once, impostor) = (new_key(), new_key(), new_key(), new_key());
        // Claims to be the extension, but does not have its permanent key.
        let (mut ours, app_once) =
            Channel::accept(&app, &public_bytes(&extension), &public_bytes(&once)).expect("app");
        let mut fake = connect(&impostor, &once, &public_bytes(&app), &app_once);
        let sealed = fake.seal(b"listar").expect("seal");
        assert!(ours.open(&sealed).is_err());

        // Claims to be the application: the extension uses the key stored at pairing.
        let (mut false_app, false_once) =
            Channel::accept(&impostor, &public_bytes(&extension), &public_bytes(&once))
                .expect("fake");
        let mut real = connect(&extension, &once, &public_bytes(&app), &false_once);
        let sealed = real.seal(b"senha mestre").expect("seal");
        assert!(false_app.open(&sealed).is_err());
    }

    #[test]
    fn the_code_depends_on_every_part() {
        let keys = [public_bytes(&new_key()), public_bytes(&new_key())];
        let code = pairing_code(&keys[0], &[1; 32], &keys[1], &[2; 32]);
        assert_eq!(code.len(), 6);
        assert_eq!(code, pairing_code(&keys[0], &[1; 32], &keys[1], &[2; 32]));
        let others = (3..40u8)
            .flat_map(|n| {
                [
                    pairing_code(&keys[0], &[n; 32], &keys[1], &[2; 32]),
                    pairing_code(&keys[0], &[1; 32], &keys[1], &[n; 32]),
                ]
            })
            .filter(|other| *other == code)
            .count();
        assert_eq!(others, 0);
        assert_ne!(
            commitment(&keys[0], &[1; 32]),
            commitment(&keys[1], &[1; 32])
        );
    }

    #[test]
    fn a_point_off_the_curve_is_refused() {
        let mut bad = [7u8; PUBLIC_KEY_LEN];
        bad[0] = 4;
        assert!(Channel::accept(&new_key(), &bad, &public_bytes(&new_key())).is_err());
    }
}
