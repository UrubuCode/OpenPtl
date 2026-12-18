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

#[cfg(test)]
mod tests {
    use super::*;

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
