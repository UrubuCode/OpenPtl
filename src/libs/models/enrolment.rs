//! Codes that let a program register itself, once.
//!
//! # Why a code at all
//!
//! Identity on this channel is a public key, and a key is only worth
//! something once somebody has said "that one is mine". Until now the
//! built-in bridge skipped that question by being recognised from its
//! executable — a path only it had. A code replaces it: the person makes
//! one in the window, the program presents it the first time it runs, and
//! from then on every application registers the same way. One door, and
//! no special case to keep working.
//!
//! Not to be confused with `backend/browser/pairing.rs`, which runs the
//! other way round — the extension shows a code and the person types it
//! here — and keeps nothing on disk. If that one ever moves to this
//! model the two become one; until then they are separate on purpose.
//!
//! # The code is a ticket, never a credential
//!
//! It travels on a command line and sits in the client's configuration
//! file in plain text — the process list of this user reads one, and
//! anything that can open the file reads the other. So it must be worth
//! nothing after it is used:
//!
//! - **single use**: the first key to present it takes it, and it is
//!   spent;
//! - **short lived**: it expires on its own, used or not;
//! - **stored hashed**: OpenPtl keeps `SHA-256` of it, never the text, so
//!   a copy of the vault does not hand over an unspent code.
//!
//! What the code buys is one thing: the right to bind a key to this
//! application **without asking the person a second time** — they already
//! answered by making it. Everything after that is the ordinary signed
//! challenge, and the private key never crosses the channel.
//!
//! # What it does not buy
//!
//! Between making a code and the program using it there is a window where
//! something else can read the configuration file and enrol in its place.
//! The short life narrows it; the window showing the fingerprint of the
//! key that enrolled is what lets the person notice. It is a mitigation
//! and not a cure, and the screen says so rather than implying otherwise.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How long a code lasts. Long enough to paste a command into a client
/// and start it; short enough that one forgotten in a file is dead.
pub const ENROLMENT_MINUTES: i64 = 10;

/// Bytes of randomness behind a code.
///
/// 16 is well past guessing, and what it spells is short enough that
/// somebody can read it off the screen if the clipboard fails them.
pub const ENROLMENT_BYTES: usize = 16;

/// A code waiting to be used, as it is stored.
///
/// Never the code itself: a vault that leaked would otherwise hand over
/// every unspent one.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Enrolment {
    /// `SHA-256` of the code, in lowercase hex.
    pub digest: String,
    /// The application entry this code enrols into. It exists from the
    /// moment the code is made, so the person can set permissions before
    /// the program has ever run.
    pub app_key: String,
    /// What the person called it when they made the code.
    pub label: String,
    /// `mcp`, `cli`, … the kind the catalogue offered.
    pub kind: String,
    pub created_at: i64,
    pub expires_at: i64,
}

impl Enrolment {
    /// Whether this code may still be spent at `now`.
    pub fn open_at(&self, now: i64) -> bool {
        !self.digest.is_empty() && now < self.expires_at
    }

    /// Whether the presented code is this one.
    ///
    /// Compared as digests, because the text is not kept.
    pub fn matches(&self, code: &str) -> bool {
        !self.digest.is_empty() && digest_of(code) == self.digest
    }
}

/// `SHA-256` of a code, in lowercase hex.
pub fn digest_of(code: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(normalise(code).as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The form a code is compared in: letters and digits only, upper case.
///
/// Somebody retyping one from the screen adds spaces and dashes, and
/// loses the case. A code refused for that reads as a code that is
/// wrong, and they generate another instead of looking at what happened.
pub fn normalise(code: &str) -> String {
    code.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_matched_by_its_digest_and_never_kept() {
        let waiting = Enrolment {
            digest: digest_of("ABCD-EFGH"),
            expires_at: i64::MAX,
            ..Enrolment::default()
        };
        assert!(waiting.matches("ABCD-EFGH"));
        assert!(!waiting.matches("ABCD-EFGZ"));
        assert!(
            !waiting.digest.contains("ABCD"),
            "o codigo ficou guardado em claro",
        );
    }

    /// Typed by hand, a code arrives with spaces, dashes or in lower
    /// case. Refusing those reads as the code being wrong.
    #[test]
    fn spacing_and_case_do_not_change_a_code() {
        let canonical = digest_of("ABCDEFGH");
        assert_eq!(digest_of("abcd-efgh"), canonical);
        assert_eq!(digest_of(" ABCD EFGH "), canonical);
        assert_eq!(digest_of("A-B-C-D-E-F-G-H"), canonical);
    }

    #[test]
    fn a_code_closes_when_it_expires() {
        let waiting = Enrolment {
            digest: digest_of("X"),
            expires_at: 1_000,
            ..Enrolment::default()
        };
        assert!(waiting.open_at(999));
        assert!(!waiting.open_at(1_000), "a borda ja esta fora");
        assert!(!waiting.open_at(1_001));
    }

    /// An empty slot must not be a code that matches everything.
    #[test]
    fn an_empty_slot_matches_nothing() {
        let empty = Enrolment::default();
        assert!(!empty.matches(""));
        assert!(!empty.open_at(0));
    }
}

/// A fresh code, in groups of four for somebody reading it aloud.
///
/// Crockford-ish base32 without the letters that are read as digits:
/// a code is typed by hand often enough that confusing `O` with `0`
/// costs more than the four extra symbols are worth.
pub fn fresh_code() -> String {
    use rand::rngs::OsRng;
    use rand::RngCore;

    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = vec![0u8; ENROLMENT_BYTES];
    OsRng.fill_bytes(&mut bytes);
    let mut code = String::with_capacity(ENROLMENT_BYTES + ENROLMENT_BYTES / 4);
    for (at, byte) in bytes.iter().enumerate() {
        if at > 0 && at % 4 == 0 {
            code.push('-');
        }
        code.push(ALPHABET[(*byte as usize) % ALPHABET.len()] as char);
    }
    code
}

#[cfg(test)]
mod code_tests {
    use super::*;

    /// Two codes in a row must not be the same, and the alphabet must
    /// not hold the characters people misread.
    #[test]
    fn a_code_is_fresh_and_readable() {
        let first = fresh_code();
        let second = fresh_code();
        assert_ne!(first, second);
        for forbidden in ['O', '0', 'I', '1'] {
            assert!(
                !first.contains(forbidden),
                "{first} tem {forbidden}, que se le errado",
            );
        }
        assert!(first.contains('-'), "sem grupos: {first}");
        assert_eq!(normalise(&first).len(), ENROLMENT_BYTES);
    }
}

/// One entry of the published extensions catalogue.
///
/// Carries links and never instructions: whoever explains how to
/// install a third-party client is that client, and a copy of their
/// steps here goes stale without anybody noticing.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExtensionEntry {
    pub id: String,
    pub label: String,
    pub summary: String,
    pub kind: String,
    pub homepage: String,
    pub instructions: String,
}

/// What the key of an entry waiting for its code looks like.
///
/// A prefix and not a flag: the key is what every other part of the
/// system matches on, so "has no key yet" has to be visible in the key
/// itself or each of them needs a second thing to check.
pub const PENDING_PREFIX: &str = "pending:";
