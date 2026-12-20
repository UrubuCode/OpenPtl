//! Secret text that is wiped from memory when it is dropped.

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// A password or private key stored in the vault.
///
/// What this solves is narrow, and it is worth saying what: when the vault is
/// locked, the in-memory payload is dropped, and without zeroing the buffer the
/// secret stays in the freed heap until something reuses that memory. A memory
/// dump, a hibernation file or a crash dump taken AFTER locking still
/// contained it.
///
/// What this does NOT solve: while the vault is open the secret has to exist in
/// the clear to be used, and the copies that go to the interface become Slint
/// `SharedString`s, which cannot be zeroed. Protection against someone reading
/// the process memory while the vault is open does not exist, here or anywhere.
///
/// `serde(transparent)` on purpose: in positional bincode the value is encoded
/// exactly like the `String` it replaces, so changing the type does not touch
/// the on-disk format.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Hands over the content. Named like this so it stands out in review.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Never prints the content, not even by mistake in a future `{:?}`.
impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            f.write_str("SecretString(empty)")
        } else {
            f.write_str("SecretString(<hidden>)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_content() {
        let secret = SecretString::from("senha-secreta");
        let shown = format!("{:?}", secret);
        assert!(!shown.contains("senha-secreta"));
        assert!(shown.contains("<hidden>"));
    }

    /// The on-disk format cannot change: bincode is positional, and a type that
    /// serialized differently would invalidate every vault.
    #[test]
    fn it_serializes_exactly_like_the_string_it_replaces() {
        let config = bincode::config::standard();
        let como_texto = bincode::serde::encode_to_vec("abc".to_string(), config).expect("text");
        let como_segredo =
            bincode::serde::encode_to_vec(SecretString::from("abc"), config).expect("secret");
        assert_eq!(como_texto, como_segredo);

        let (voltou, _): (SecretString, _) =
            bincode::serde::decode_from_slice(&como_texto, config).expect("decode");
        assert_eq!(voltou.expose(), "abc");
    }
}
