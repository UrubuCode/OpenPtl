//! Site password generation.

use rand::rngs::OsRng;
use rand::seq::SliceRandom;

use super::models::SecretString;

const LENGTH: usize = 20;
/// The same symbols as the extension: accepted by most sites.
const SETS: [&[u8]; 4] = [
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    b"abcdefghijklmnopqrstuvwxyz",
    b"0123456789",
    b"!@#$%&*?",
];

/// Twenty characters, with at least one of each group.
pub fn generate() -> SecretString {
    let all = SETS.concat();
    let pick = |set: &[u8]| char::from(*set.choose(&mut OsRng).expect("group with characters"));

    let mut chars: Vec<char> = SETS.iter().map(|set| pick(set)).collect();
    chars.extend((SETS.len()..LENGTH).map(|_| pick(&all)));
    // Otherwise the first ones would always be one of each group, in order.
    chars.shuffle(&mut OsRng);
    chars.into_iter().collect::<String>().into()
}

/// Bytes of a generated secret: 32, which is the floor for anyone who takes this seriously.
const SECRET_BYTES: usize = 32;
/// The alphabet of a secret. No symbols and none of the characters that get
/// confused: a secret almost always ends up in a header, a URL or a
/// configuration file, where `/`, `+` and `=` need escaping and
/// `l`, `1`, `O` and `0` make someone mistype when typing blind.
const SECRET_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";

/// An opaque secret, for an API token, webhook or service key.
///
/// It is not the same thing as a password, and that is why it does not reuse `generate`.
/// A password is made for a person to type and to pass a site's rules;
/// a secret is copied and pasted by a machine, so it is worth more
/// entropy and fewer symbols.
pub fn generate_secret() -> SecretString {
    let mut chars = String::with_capacity(SECRET_BYTES * 2);
    for _ in 0..SECRET_BYTES * 2 {
        let byte = SECRET_ALPHABET
            .choose(&mut OsRng)
            .expect("alphabet with characters");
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
                    "{letter} does not belong to the alphabet",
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
