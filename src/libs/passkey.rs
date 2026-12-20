//! Passkeys (WebAuthn): builds and signs what the site checks.
//!
//! Pure module. The address comes from the browser, and it is what goes into what is
//! signed: a signature made for a fake site is no good on the real one.

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::SecretKey;
use reqwest::Url;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::browser_channel::{new_key, public_bytes};
use super::models::{Passkey, SecretString};

/// ES256, the only algorithm every site accepts.
pub const ALGORITHM: i32 = -7;

const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
/// Syncable and synced. The site refuses the key if this changes later.
const BACKED_UP: u8 = 0x08 | 0x10;
const HAS_CREDENTIAL: u8 = 0x40;

/// SPKI header of a P-256 key; the point comes after it.
const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

#[derive(Clone, Copy)]
pub enum Ceremony {
    Create,
    Get,
}

/// What goes back to the site on create.
pub struct Attestation {
    pub client_data: String,
    pub auth_data: Vec<u8>,
    pub object: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// What goes back to the site on sign-in.
pub struct Assertion {
    pub client_data: String,
    pub auth_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// The domain the key belongs to, or nothing if the page cannot ask for it.
///
/// `wanted` is the page's `rp.id`: the host itself or a parent of it, without going past the
/// registrable domain. Without this, `a.github.io` would use the keys of `b`.
pub fn relying_party(origin: &str, wanted: Option<&str>) -> Option<String> {
    let url = Url::parse(origin).ok()?;
    let host = url.domain()?;
    let local = host == "localhost";
    if url.scheme() != "https" && !(local && url.scheme() == "http") {
        return None;
    }
    let wanted = wanted.unwrap_or(host);
    if wanted == host {
        return Some(host.to_string());
    }
    let parent = host.strip_suffix(wanted)?.ends_with('.');
    let base = psl::domain_str(host)?;
    let inside = wanted == base || wanted.strip_suffix(base)?.ends_with('.');
    (parent && inside).then(|| wanted.to_string())
}

/// New pair. The record's `id` is also the identifier the site keeps.
pub fn generate(rp_id: String) -> Passkey {
    let secret = Zeroizing::new(new_key().to_bytes().to_vec());
    Passkey {
        id: Uuid::new_v4().to_string(),
        rp_id,
        secret: SecretString::from(URL_SAFE_NO_PAD.encode(secret.as_slice())),
        ..Passkey::default()
    }
}

/// How the site knows the key.
pub fn credential_id(passkey: &Passkey) -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(Uuid::parse_str(&passkey.id)?.as_bytes()))
}

pub fn attest(
    passkey: &Passkey,
    origin: &str,
    challenge: &str,
    verified: bool,
) -> Result<Attestation> {
    let client_data = client_data(Ceremony::Create, origin, challenge)?;
    let point = public_bytes(&secret_key(passkey)?);
    let id = Uuid::parse_str(&passkey.id)?;

    let mut auth_data = auth_data(&passkey.rp_id, HAS_CREDENTIAL, verified);
    // Authenticator model: zeros, so as not to announce itself to the site.
    auth_data.extend([0; 16]);
    auth_data.extend([0, 16]);
    auth_data.extend(id.as_bytes());
    // Public key in COSE: {1: 2 (EC2), 3: -7, -1: 1 (P-256), -2: x, -3: y}.
    auth_data.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
    auth_data.extend(&point[1..33]);
    auth_data.extend([0x22, 0x58, 0x20]);
    auth_data.extend(&point[33..]);

    // CBOR: {"fmt": "none", "attStmt": {}, "authData": bytes}.
    let mut object = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
    object.push(u8::try_from(auth_data.len())?);
    object.extend(&auth_data);

    let public_key = [&SPKI_PREFIX[..], &point[..]].concat();
    Ok(Attestation {
        client_data,
        auth_data,
        object,
        public_key,
    })
}

pub fn assert(
    passkey: &Passkey,
    origin: &str,
    challenge: &str,
    verified: bool,
) -> Result<Assertion> {
    let client_data = client_data(Ceremony::Get, origin, challenge)?;
    let auth_data = auth_data(&passkey.rp_id, 0, verified);
    let mut signed = auth_data.clone();
    signed.extend(Sha256::digest(client_data.as_bytes()));
    let signature: Signature = SigningKey::from(secret_key(passkey)?).sign(&signed);
    Ok(Assertion {
        client_data,
        auth_data,
        signature: signature.to_der().as_bytes().to_vec(),
    })
}

fn secret_key(passkey: &Passkey) -> Result<SecretKey> {
    let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(passkey.secret.expose())?);
    SecretKey::from_slice(&bytes).map_err(|_| anyhow!("Unreadable passkey"))
}

fn auth_data(rp_id: &str, extra: u8, verified: bool) -> Vec<u8> {
    let mut data = Sha256::digest(rp_id.as_bytes()).to_vec();
    let checked = if verified { USER_VERIFIED } else { 0 };
    data.push(USER_PRESENT | BACKED_UP | extra | checked);
    // Counter always zero: between synced devices it would walk
    // backwards, and the site would take it for a clone.
    data.extend([0; 4]);
    data
}

fn client_data(ceremony: Ceremony, origin: &str, challenge: &str) -> Result<String> {
    /// The order of the fields is the standard's.
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ClientData<'a> {
        r#type: &'a str,
        challenge: &'a str,
        origin: String,
        cross_origin: bool,
    }
    if challenge.is_empty() || URL_SAFE_NO_PAD.decode(challenge).is_err() {
        return Err(anyhow!("invalid_challenge"));
    }
    Ok(serde_json::to_string(&ClientData {
        r#type: match ceremony {
            Ceremony::Create => "webauthn.create",
            Ceremony::Get => "webauthn.get",
        },
        challenge,
        origin: Url::parse(origin)?.origin().ascii_serialization(),
        cross_origin: false,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Verifier, VerifyingKey};

    const ORIGIN: &str = "https://conta.exemplo.com.br";

    #[test]
    fn a_page_only_reaches_its_own_domain() {
        for (origin, wanted, expected) in [
            (ORIGIN, None, Some("conta.exemplo.com.br")),
            (ORIGIN, Some("exemplo.com.br"), Some("exemplo.com.br")),
            (ORIGIN, Some("com.br"), None),
            (ORIGIN, Some("br"), None),
            (ORIGIN, Some("outro.com.br"), None),
            (ORIGIN, Some("a.conta.exemplo.com.br"), None),
            (ORIGIN, Some("plo.com.br"), None),
            (ORIGIN, Some(""), None),
            ("https://joao.github.io", Some("github.io"), None),
            ("https://joao.github.io", Some("maria.github.io"), None),
            ("http://exemplo.com.br", None, None),
            ("https://127.0.0.1", None, None),
            ("http://localhost:8080", None, Some("localhost")),
            ("http://localhost.evil.com", None, None),
            ("null", None, None),
        ] {
            let found = relying_party(origin, wanted);
            assert_eq!(found.as_deref(), expected, "{origin} {wanted:?}");
        }
    }

    #[test]
    fn the_signature_checks_with_the_key_the_site_received() {
        let passkey = generate("exemplo.com.br".into());
        let made = attest(&passkey, ORIGIN, "ZGVzYWZpbw", false).expect("create");
        assert_eq!(made.auth_data.len(), 37 + 16 + 2 + 16 + 77);
        assert_eq!(made.auth_data[32], 0x59);
        assert!(made.object.ends_with(&made.auth_data));

        let used = assert(&passkey, ORIGIN, "ZGVzYWZpbw", true).expect("use");
        assert_eq!(
            used.auth_data[32], 0x1d,
            "verified, and without a credential"
        );
        assert_eq!(
            used.client_data,
            format!(
                r#"{{"type":"webauthn.get","challenge":"ZGVzYWZpbw","origin":"{ORIGIN}","crossOrigin":false}}"#
            )
        );
        let key = VerifyingKey::from_sec1_bytes(&made.public_key[26..]).expect("key");
        let signature = Signature::from_der(&used.signature).expect("der");
        let mut signed = used.auth_data.clone();
        signed.extend(Sha256::digest(used.client_data.as_bytes()));
        key.verify(&signed, &signature).expect("signature");
        signed[0] ^= 1;
        assert!(key.verify(&signed, &signature).is_err());
    }

    #[test]
    fn a_challenge_cannot_smuggle_json() {
        let passkey = generate("exemplo.com.br".into());
        for bad in ["", "a\",\"origin\":\"x", "a b", "a+b/"] {
            assert!(assert(&passkey, ORIGIN, bad, false).is_err(), "{bad}");
        }
    }
}
