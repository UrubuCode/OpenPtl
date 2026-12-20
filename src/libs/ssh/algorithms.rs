//! The algorithms this build of the SSH library really has.
//!
//! Every list comes from russh itself, never from a table typed here: a name
//! typed by hand is a name the server refuses for a reason nobody can see.
//! The order is the library's own preference order (what `Preferred::DEFAULT`
//! offers), followed by what is compiled in but not offered by default.
//!
//! Zero chosen ids means "the library's default", so nothing here ever
//! writes today's default into a stored setting.

use russh::keys::Algorithm;
use russh::{cipher, kex, mac, Preferred};

/// Which list of algorithms is being talked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    KeyExchange,
    Cipher,
    Mac,
    HostKey,
}

impl Category {
    /// The id the interface sends back.
    ///
    /// There is no `id()` going the other way: nothing in the product turns a
    /// category into a string, and a pair of functions where only one has a
    /// caller is a pair that drifts. The strings are pinned instead by the
    /// test in `ui/connection_editor_flow.rs`, which reads the Slint source.
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "kex" => Some(Category::KeyExchange),
            "cipher" => Some(Category::Cipher),
            "mac" => Some(Category::Mac),
            "host_key" => Some(Category::HostKey),
            _ => None,
        }
    }
}

/// One algorithm this build really has.
pub struct Choice {
    /// The wire name, e.g. "curve25519-sha256". The id everywhere.
    pub id: String,
    /// Weak, kept only for compatibility; shown apart in the interface.
    pub weak: bool,
}

/// Everything on offer, in the library's own preference order.
pub fn available(category: Category) -> Vec<Choice> {
    names(category)
        .into_iter()
        .map(|id| Choice {
            weak: is_weak(category, &id),
            id,
        })
        .collect()
}

/// Drops the ids this build does not know, keeping the given order.
///
/// A vault synced from a newer build carries names we have never heard of,
/// and losing the whole list over one of them would be worse than losing
/// the one.
pub fn clean(category: Category, chosen: &[String]) -> Vec<String> {
    let known = names(category);
    let mut kept: Vec<String> = Vec::new();
    for id in chosen {
        if known.contains(id) && !kept.contains(id) {
            kept.push(id.clone());
        }
    }
    kept
}

/// What a careful person would turn off. Decided by the name's content, so a
/// new weak variant a later russh adds is caught without editing a list.
fn is_weak(category: Category, id: &str) -> bool {
    match category {
        Category::KeyExchange => id.contains("sha1"),
        Category::Cipher => id.contains("cbc") || id.contains("3des"),
        Category::Mac => id.contains("sha1"),
        // `ssh-rsa` is RSA signed with SHA-1.
        Category::HostKey => id == "ssh-rsa",
    }
}

/// The wire names, default order first and then the rest of what is compiled
/// in. The null algorithms and the protocol's extension markers are not
/// algorithms a person chooses.
fn names(category: Category) -> Vec<String> {
    let default = Preferred::DEFAULT;
    let mut all: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        if !all.iter().any(|held| held == name) {
            all.push(name.to_string());
        }
    };
    match category {
        Category::KeyExchange => {
            default
                .kex
                .iter()
                .filter(|name| !is_extension(name))
                .for_each(|name| push(name.as_ref()));
            kex::ALL_KEX_ALGORITHMS
                .iter()
                .filter(|name| ***name != kex::NONE)
                .for_each(|name| push(name.as_ref()));
        }
        Category::Cipher => {
            default.cipher.iter().for_each(|name| push(name.as_ref()));
            cipher::ALL_CIPHERS
                .iter()
                .filter(|name| ***name != cipher::NONE && ***name != cipher::CLEAR)
                .for_each(|name| push(name.as_ref()));
        }
        Category::Mac => {
            default.mac.iter().for_each(|name| push(name.as_ref()));
            mac::ALL_MAC_ALGORITHMS
                .iter()
                .filter(|name| ***name != mac::NONE)
                .for_each(|name| push(name.as_ref()));
        }
        Category::HostKey => {
            default
                .key
                .iter()
                .for_each(|algorithm| push(algorithm.as_ref()));
        }
    }
    all
}

/// Key-exchange names that are protocol markers, not algorithms.
fn is_extension(name: &kex::Name) -> bool {
    [
        kex::EXTENSION_SUPPORT_AS_CLIENT,
        kex::EXTENSION_SUPPORT_AS_SERVER,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
    ]
    .contains(name)
}

/// The markers that must follow any key-exchange list we hand the library:
/// without them a narrowed list silently loses strict KEX, which is the
/// protection against the Terrapin attack.
pub(super) fn kex_markers() -> [kex::Name; 4] {
    [
        kex::EXTENSION_SUPPORT_AS_CLIENT,
        kex::EXTENSION_SUPPORT_AS_SERVER,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
    ]
}

// -- Back into the library's types ---------------------------------------

pub(super) fn kex_names(chosen: &[String]) -> Vec<kex::Name> {
    let mut found: Vec<kex::Name> = clean(Category::KeyExchange, chosen)
        .iter()
        .filter_map(|id| kex::ALL_KEX_ALGORITHMS.iter().find(|n| n.as_ref() == id))
        .map(|name| **name)
        .collect();
    found.extend(kex_markers());
    found
}

pub(super) fn cipher_names(chosen: &[String]) -> Vec<cipher::Name> {
    clean(Category::Cipher, chosen)
        .iter()
        .filter_map(|id| cipher::ALL_CIPHERS.iter().find(|n| n.as_ref() == id))
        .map(|name| **name)
        .collect()
}

pub(super) fn mac_names(chosen: &[String]) -> Vec<mac::Name> {
    clean(Category::Mac, chosen)
        .iter()
        .filter_map(|id| mac::ALL_MAC_ALGORITHMS.iter().find(|n| n.as_ref() == id))
        .map(|name| **name)
        .collect()
}

pub(super) fn host_key_algorithms(chosen: &[String]) -> Vec<Algorithm> {
    clean(Category::HostKey, chosen)
        .iter()
        .filter_map(|id| {
            Preferred::DEFAULT
                .key
                .iter()
                .find(|algorithm| algorithm.to_string() == *id)
                .cloned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATEGORIES: [Category; 4] = [
        Category::KeyExchange,
        Category::Cipher,
        Category::Mac,
        Category::HostKey,
    ];

    /// The whole point: fails the moment the inventory and the library drift.
    #[test]
    fn every_offered_id_parses_back_into_its_type() {
        for category in CATEGORIES {
            let ids: Vec<String> = available(category).into_iter().map(|c| c.id).collect();
            assert!(!ids.is_empty(), "{category:?} has nothing on offer");
            let back = match category {
                Category::KeyExchange => kex_names(&ids).len() - kex_markers().len(),
                Category::Cipher => cipher_names(&ids).len(),
                Category::Mac => mac_names(&ids).len(),
                Category::HostKey => host_key_algorithms(&ids).len(),
            };
            assert_eq!(back, ids.len(), "{category:?} lost an id");
        }
    }

    #[test]
    fn an_unknown_name_is_dropped_and_the_rest_kept_in_order() {
        let chosen = vec![
            "aes256-ctr".to_string(),
            "cipher-from-the-future".to_string(),
            "chacha20-poly1305@openssh.com".to_string(),
        ];
        assert_eq!(
            clean(Category::Cipher, &chosen),
            vec!["aes256-ctr", "chacha20-poly1305@openssh.com"]
        );
    }

    #[test]
    fn narrowing_key_exchange_keeps_strict_kex() {
        let names = kex_names(&["curve25519-sha256".to_string()]);
        assert!(names.contains(&kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT));
    }

    #[test]
    fn nothing_offered_is_a_protocol_marker_or_null() {
        for choice in available(Category::KeyExchange) {
            assert!(choice.id != "none" && !choice.id.starts_with("ext-info"));
        }
        assert!(!available(Category::Cipher).iter().any(|c| c.id == "none"));
    }

    #[test]
    fn the_four_ids_are_the_ones_the_interface_sends() {
        assert_eq!(Category::parse("kex"), Some(Category::KeyExchange));
        assert_eq!(Category::parse("cipher"), Some(Category::Cipher));
        assert_eq!(Category::parse("mac"), Some(Category::Mac));
        assert_eq!(Category::parse("host_key"), Some(Category::HostKey));
        assert_eq!(Category::parse("host-key"), None);
    }
}
