//! Canal cifrado entre a extensão e o aplicativo.
//!
//! A ponte no meio do caminho é só um repassador, e o manifesto dela fica numa
//! área que qualquer programa do usuário escreve. Por isso ela não é de
//! confiança: vê apenas quadros cifrados.
//!
//! Cada lado tem uma chave P-256 permanente, trocada no pareamento, e gera
//! outra por conexão. A chave da conexão mistura os quatro cruzamentos, na
//! linha do padrão KK da família Noise:
//!
//! - permanente com permanente e com efêmera: só quem foi pareado chega à
//!   mesma chave, nos dois sentidos;
//! - efêmera com efêmera: descobrir a chave permanente depois não abre o que
//!   já passou, e quadro de uma conexão não serve em outra.
//!
//! P-256 e AES-GCM porque são o que o navegador oferece sem biblioteca.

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

const CHANNEL_LABEL: &[u8] = b"openptl/v1/canal";
const COMMIT_LABEL: &[u8] = b"openptl/v1/pareamento/compromisso";
const CODE_LABEL: &[u8] = b"openptl/v1/pareamento/codigo";
/// Ponto não comprimido, como o WebCrypto exporta.
pub const PUBLIC_KEY_LEN: usize = 65;

pub type PublicBytes = [u8; PUBLIC_KEY_LEN];

pub fn new_key() -> SecretKey {
    loop {
        let mut bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        // Falha só para zero ou fora da ordem da curva: sorteia de novo.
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

/// Uma conexão. Um contador por sentido faz de nonce e recusa repetição,
/// omissão e troca de ordem.
pub struct Channel {
    open: Aes256Gcm,
    seal: Aes256Gcm,
    received: u64,
    sent: u64,
}

impl Channel {
    /// Lado do aplicativo. Devolve também a chave efêmera a mandar de volta.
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
            .map_err(|_| anyhow!("Quadro inválido no canal do navegador"))?;
        self.received += 1;
        Ok(Zeroizing::new(plain))
    }

    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let sealed = self
            .seal
            .encrypt(&nonce(self.sent), plain)
            .map_err(|_| anyhow!("Falha ao cifrar para o navegador"))?;
        self.sent += 1;
        Ok(sealed)
    }
}

struct Keys {
    from_extension: Aes256Gcm,
    from_app: Aes256Gcm,
}

/// `ours` e `theirs` na ordem [permanente, efêmera]. O resultado é o mesmo dos
/// dois lados porque cada cruzamento entra numa posição fixa.
fn mix(ours: [&SecretKey; 2], theirs: [&PublicBytes; 2], transcript: &[&[u8]]) -> Result<Keys> {
    let parse = |bytes: &PublicBytes| {
        PublicKey::from_sec1_bytes(bytes).map_err(|_| anyhow!("Chave pública inválida"))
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
            .map_err(|_| anyhow!("Falha ao derivar a chave do canal"))?;
        Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| anyhow!("Chave de canal inválida"))
    };
    Ok(Keys {
        from_extension: derive(b"extensao")?,
        from_app: derive(b"aplicativo")?,
    })
}

fn nonce(counter: u64) -> Nonce<aes_gcm::aead::consts::U12> {
    let mut bytes = [0u8; 12];
    bytes[4..].copy_from_slice(&counter.to_be_bytes());
    bytes.into()
}

/// Todas as partes têm tamanho fixo, então concatenar não é ambíguo.
fn digest(label: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(label);
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// O que a extensão manda antes de conhecer a chave e o número do aplicativo.
///
/// Sem este passo, um programa no meio escolheria a própria chave DEPOIS de
/// ver as outras, testando até o código bater nas duas telas.
pub fn commitment(extension: &PublicBytes, salt: &[u8; 32]) -> [u8; 32] {
    digest(COMMIT_LABEL, &[extension, salt])
}

/// Seis algarismos que a extensão mostra e o usuário digita no aplicativo.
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

    /// O lado da extensão, para os testes daqui e os da fachada.
    pub fn connect(
        extension: &SecretKey,
        once: &SecretKey,
        app: &PublicBytes,
        app_once: &PublicBytes,
    ) -> Channel {
        let parts: [&[u8]; 4] = [&public_bytes(extension), app, &public_bytes(once), app_once];
        // Visto deste lado, os dois cruzamentos do meio trocam de lugar.
        let parse = |bytes: &PublicBytes| PublicKey::from_sec1_bytes(bytes).expect("chave");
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
            hkdf.expand(info, &mut key).expect("derivar");
            Aes256Gcm::new_from_slice(&key).expect("chave")
        };
        Channel {
            open: derive(b"aplicativo"),
            seal: derive(b"extensao"),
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
            let sealed = extension.seal(text.as_bytes()).expect("selar");
            assert_eq!(
                app.open(&sealed).expect("abrir").as_slice(),
                text.as_bytes()
            );
            let sealed = app.seal(text.as_bytes()).expect("selar");
            assert_eq!(
                extension.open(&sealed).expect("abrir").as_slice(),
                text.as_bytes()
            );
        }
    }

    #[test]
    fn repeated_reflected_altered_and_foreign_frames_are_refused() {
        let (mut app, mut extension) = pair();
        let first = extension.seal(b"um").expect("selar");
        let second = extension.seal(b"dois").expect("selar");
        assert!(app.open(&second).is_err(), "fora de ordem");
        app.open(&first).expect("abrir");
        assert!(app.open(&first).is_err(), "repetido");

        let ours = app.seal(b"resposta").expect("selar");
        assert!(app.open(&ours).is_err(), "refletido");

        let mut altered = second.clone();
        altered[0] ^= 1;
        assert!(app.open(&altered).is_err(), "alterado");

        let (mut other, _) = pair();
        assert!(other.open(&first).is_err(), "de outra conexão");
    }

    #[test]
    fn an_impostor_on_either_side_gets_a_different_key() {
        let (app, extension, once, impostor) = (new_key(), new_key(), new_key(), new_key());
        // Diz ser a extensão, mas não tem a chave permanente dela.
        let (mut ours, app_once) =
            Channel::accept(&app, &public_bytes(&extension), &public_bytes(&once)).expect("app");
        let mut fake = connect(&impostor, &once, &public_bytes(&app), &app_once);
        let sealed = fake.seal(b"listar").expect("selar");
        assert!(ours.open(&sealed).is_err());

        // Diz ser o aplicativo: a extensão usa a chave guardada no pareamento.
        let (mut false_app, false_once) =
            Channel::accept(&impostor, &public_bytes(&extension), &public_bytes(&once))
                .expect("falso");
        let mut real = connect(&extension, &once, &public_bytes(&app), &false_once);
        let sealed = real.seal(b"senha mestre").expect("selar");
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
