//! Chaves de acesso (WebAuthn): monta e assina o que o site confere.
//!
//! Módulo puro. O endereço vem do navegador, e é ele que entra no que se
//! assina: uma assinatura feita para um site falso não serve no verdadeiro.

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

/// ES256, o único algoritmo que todo site aceita.
pub const ALGORITHM: i32 = -7;

const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
/// Sincronizável e sincronizada. O site recusa a chave se isto mudar depois.
const BACKED_UP: u8 = 0x08 | 0x10;
const HAS_CREDENTIAL: u8 = 0x40;

/// Cabeçalho SPKI de uma chave P-256; depois dele vem o ponto.
const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

#[derive(Clone, Copy)]
pub enum Ceremony {
    Create,
    Get,
}

/// O que volta ao site ao criar.
pub struct Attestation {
    pub client_data: String,
    pub auth_data: Vec<u8>,
    pub object: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// O que volta ao site ao entrar.
pub struct Assertion {
    pub client_data: String,
    pub auth_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// O domínio a que a chave pertence, ou nada se a página não pode pedi-lo.
///
/// `wanted` é o `rp.id` da página: o próprio host ou um pai dele, sem passar do
/// domínio registrável. Sem isto, `a.github.io` usaria as chaves de `b`.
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

/// Par novo. O `id` do registro é também o identificador que o site guarda.
pub fn generate(rp_id: String) -> Passkey {
    let secret = Zeroizing::new(new_key().to_bytes().to_vec());
    Passkey {
        id: Uuid::new_v4().to_string(),
        rp_id,
        secret: SecretString::from(URL_SAFE_NO_PAD.encode(secret.as_slice())),
        ..Passkey::default()
    }
}

/// Como o site conhece a chave.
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
    // Modelo do autenticador: zeros, para não se anunciar ao site.
    auth_data.extend([0; 16]);
    auth_data.extend([0, 16]);
    auth_data.extend(id.as_bytes());
    // Chave pública em COSE: {1: 2 (EC2), 3: -7, -1: 1 (P-256), -2: x, -3: y}.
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
    SecretKey::from_slice(&bytes).map_err(|_| anyhow!("Chave de acesso ilegível"))
}

fn auth_data(rp_id: &str, extra: u8, verified: bool) -> Vec<u8> {
    let mut data = Sha256::digest(rp_id.as_bytes()).to_vec();
    let checked = if verified { USER_VERIFIED } else { 0 };
    data.push(USER_PRESENT | BACKED_UP | extra | checked);
    // Contador sempre zero: entre aparelhos sincronizados ele andaria para
    // trás, e o site tomaria por clone.
    data.extend([0; 4]);
    data
}

fn client_data(ceremony: Ceremony, origin: &str, challenge: &str) -> Result<String> {
    /// A ordem dos campos é a da norma.
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ClientData<'a> {
        r#type: &'a str,
        challenge: &'a str,
        origin: String,
        cross_origin: bool,
    }
    if challenge.is_empty() || URL_SAFE_NO_PAD.decode(challenge).is_err() {
        return Err(anyhow!("desafio_invalido"));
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
        let made = attest(&passkey, ORIGIN, "ZGVzYWZpbw", false).expect("criar");
        assert_eq!(made.auth_data.len(), 37 + 16 + 2 + 16 + 77);
        assert_eq!(made.auth_data[32], 0x59);
        assert!(made.object.ends_with(&made.auth_data));

        let used = assert(&passkey, ORIGIN, "ZGVzYWZpbw", true).expect("usar");
        assert_eq!(used.auth_data[32], 0x1d, "verificado, e sem credencial");
        assert_eq!(
            used.client_data,
            format!(
                r#"{{"type":"webauthn.get","challenge":"ZGVzYWZpbw","origin":"{ORIGIN}","crossOrigin":false}}"#
            )
        );
        let key = VerifyingKey::from_sec1_bytes(&made.public_key[26..]).expect("chave");
        let signature = Signature::from_der(&used.signature).expect("der");
        let mut signed = used.auth_data.clone();
        signed.extend(Sha256::digest(used.client_data.as_bytes()));
        key.verify(&signed, &signature).expect("assinatura");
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
