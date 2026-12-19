//! Geração de senha de site.

use rand::rngs::OsRng;
use rand::seq::SliceRandom;

use super::models::SecretString;

const LENGTH: usize = 20;
/// Os mesmos símbolos da extensão: aceitos pela maioria dos sites.
const SETS: [&[u8]; 4] = [
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    b"abcdefghijklmnopqrstuvwxyz",
    b"0123456789",
    b"!@#$%&*?",
];

/// Vinte caracteres, com ao menos um de cada grupo.
pub fn generate() -> SecretString {
    let all = SETS.concat();
    let pick = |set: &[u8]| char::from(*set.choose(&mut OsRng).expect("grupo com caracteres"));

    let mut chars: Vec<char> = SETS.iter().map(|set| pick(set)).collect();
    chars.extend((SETS.len()..LENGTH).map(|_| pick(&all)));
    // Senão os primeiros seriam sempre um de cada grupo, em ordem.
    chars.shuffle(&mut OsRng);
    chars.into_iter().collect::<String>().into()
}

/// Bytes de um segredo gerado: 32, que é o piso de quem leva isto a sério.
const SECRET_BYTES: usize = 32;
/// O alfabeto de um segredo. Sem símbolos e sem os caracteres que se
/// confundem: um segredo quase sempre vai parar num cabeçalho, numa URL ou
/// num arquivo de configuração, onde `/`, `+` e `=` precisam de escape e
/// `l`, `1`, `O` e `0` fazem alguém digitar errado às cegas.
const SECRET_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";

/// Um segredo opaco, para token de API, webhook ou chave de serviço.
///
/// Não é a mesma coisa que uma senha, e por isso não reaproveita `generate`.
/// Uma senha é feita para uma pessoa digitar e para passar na regra de um
/// site; um segredo é copiado e colado por uma máquina, então vale mais
/// entropia e menos símbolo.
pub fn generate_secret() -> SecretString {
    let mut chars = String::with_capacity(SECRET_BYTES * 2);
    for _ in 0..SECRET_BYTES * 2 {
        let byte = SECRET_ALPHABET
            .choose(&mut OsRng)
            .expect("alfabeto com caracteres");
        chars.push(char::from(*byte));
    }
    chars.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_long_and_has_nothing_ambiguous() {
        for _ in 0..200 {
            let secret = generate_secret();
            let text = secret.expose();
            assert_eq!(text.len(), SECRET_BYTES * 2);
            for letter in text.chars() {
                assert!(
                    SECRET_ALPHABET.contains(&(letter as u8)),
                    "{letter} nao pertence ao alfabeto",
                );
            }
        }
        assert_ne!(generate_secret(), generate_secret());
    }

    #[test]
    fn every_password_has_the_length_and_all_the_groups() {
        for _ in 0..500 {
            let password = generate();
            let bytes = password.expose().as_bytes();
            assert_eq!(bytes.len(), LENGTH);
            for set in SETS {
                assert!(bytes.iter().any(|byte| set.contains(byte)));
            }
        }
        assert_ne!(generate(), generate());
    }
}
