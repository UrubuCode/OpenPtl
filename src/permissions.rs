//! What an application may ask the vault for.
//!
//! One vocabulary for every client. Today the browser extension and the AI
//! each invented their own: the extension is all-or-nothing once paired, and
//! the AI has a single global switch plus a list of servers. A third client
//! would have invented a third. This is the shared language.
//!
//! # What a scope is, and what it is not
//!
//! A scope is a **ceiling**, never a licence. Three classes exist, and the
//! class is fixed in code — no scope can promote an operation out of its
//! class:
//!
//! 1. **Covered by a grant.** The application asks, the scope allows, it
//!    happens. Listing logins, filling a form.
//! 2. **Always asked.** The scope is necessary and not sufficient: the
//!    person confirms in the window every time, however many scopes the
//!    application holds. Opening a connection, trusting a new host key,
//!    verifying a passkey.
//! 3. **Never served.** No scope exists, and none can be added. A stored SSH
//!    private key, a TOTP seed, the master password.
//!
//! The reason class 2 exists at all: a local channel cannot prove who is on
//! the other end. Pairing proves *continuity* — "the same party you paired
//! with" — and that is the most any operating system allows here, because
//! the process that opens the channel is always our own bridge, never the
//! application itself. So for the operations where being wrong is expensive,
//! the person is the authority, not the token.
//!
//! # The labels are English, and translated where they are shown
//!
//! A scope is a `const`, so it cannot call the catalogue. The English
//! sentence IS the catalogue key: whoever draws the consent screen passes
//! `scope.label` through `lang::tr` at the moment it is drawn. That is also
//! what makes a language switch reach a dialog already on screen.
//!
//! # Scope ids are text
//!
//! Same reason as everywhere else in this project: the id is written to
//! disk, and a value already written has to survive a version that does not
//! know it. An unknown scope is refused, never guessed.

use serde::{Deserialize, Serialize};

/// A named permission an application may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// Stable text. Never change one that has shipped.
    pub id: &'static str,
    /// What the consent screen says. Written for the person, not for us:
    /// it has to be true even when it is unflattering.
    pub label: &'static str,
    /// Why it is uncomfortable, when it is. Empty when it is not.
    pub caution: &'static str,
}

const fn scope(id: &'static str, label: &'static str, caution: &'static str) -> Scope {
    Scope { id, label, caution }
}

/// The catalogue. Adding a scope is adding a line here.
///
/// Six, deliberately. A longer list reads as fine-grained and is not: what
/// matters is which of the three classes an operation falls into, and no
/// amount of splitting changes that.
/// Stable ids, for the code to name a scope without repeating a string.
pub const SITES_LIST: &str = "sites.list";
pub const SITES_FILL: &str = "sites.fill";
pub const SITES_WRITE: &str = "sites.write";
pub const PASSKEYS_USE: &str = "passkeys.use";
pub const SERVERS_USE: &str = "servers.use";
pub const SERVERS_ORGANIZE: &str = "servers.organize";

pub const CATALOGUE: &[Scope] = &[
    scope(
        SITES_LIST,
        "See your logins: name, username and address",
        "",
    ),
    scope(
        SITES_FILL,
        "Fill in passwords and verification codes",
        // This is the honest wording. The origin check compares an origin
        // the CLIENT sends against the addresses of the login being asked
        // for, and the listing already hands out those addresses. It stops
        // a page from asking for another site's password; it does not stop
        // the application. Saying "only for the site you are on" would be
        // telling the person something we cannot enforce.
        "In practice this reaches the password of every login in the vault.",
    ),
    scope(
        SITES_WRITE,
        "Create, change and delete logins",
        "What is deleted goes to the bin and is gone for good in 30 days.",
    ),
    scope(
        PASSKEYS_USE,
        "List, create and use passkeys",
        "Signing still asks for your master password in the window.",
    ),
    scope(
        SERVERS_USE,
        "Connect to and run commands on released servers",
        "Applies only to the servers you release, one by one.",
    ),
    scope(
        SERVERS_ORGANIZE,
        "Organize connections: create, move, rename, delete",
        "Sees the address and username of every connection. Never a password or a key.",
    ),
];

pub fn find(id: &str) -> Option<&'static Scope> {
    CATALOGUE.iter().find(|scope| scope.id == id)
}

/// Keeps only the scopes this build knows.
///
/// An unknown id is dropped rather than refused: it comes from a newer
/// device with a bigger catalogue, and losing the whole grant over one
/// unknown line would be worse than losing the line.
pub fn clean(asked: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for id in asked {
        if find(id).is_some() && !kept.contains(id) {
            kept.push(id.clone());
        }
    }
    kept
}

/// Operations that are confirmed in the window every time, whatever the
/// application holds.
///
/// This list is not configuration and must not become configuration. Each
/// entry is here because a wrong answer costs something that cannot be
/// taken back, or because the window is the only place the person can see
/// what is really being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlwaysAsk {
    /// Registering an application, or widening its scopes. The only moment
    /// identity is established at all.
    Register,
    /// Opening a connection to a server, even in Free mode. It is when a
    /// stored credential is used in the person's name.
    Connect,
    /// A host key never seen before. Accepting syncs it to every device.
    NewHostKey,
    /// The `user verified` flag of a passkey. It tells a third party that a
    /// human was present; a scope cannot make that true.
    PasskeyVerification,
    /// Any change to how connections are organized, shown as the exact
    /// list. Changing an address points a saved password at another host.
    Organize,
    /// A password beyond the ordinary pace of form filling.
    SecretBurst,
    /// Extending how long the vault stays unlocked.
    ExtendUnlock,
}

/// Things no scope reaches, now or later.
///
/// Written down so that adding one has to be a deliberate edit of this list,
/// with a reason, rather than a new string in a catalogue.
pub const NEVER_SERVED: &[&str] = &[
    "the password or the private key of an SSH connection",
    "the seed of a verification code",
    "the private key of a passkey",
    "the master password of the vault",
];

/// What an application was granted.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Grant {
    pub scopes: Vec<String>,
}

impl Grant {
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.iter().any(|held| held == scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for scope in CATALOGUE {
            assert!(seen.insert(scope.id), "{} appears twice", scope.id);
        }
    }

    /// Every scope has to say something true to the person.
    #[test]
    fn every_scope_explains_itself() {
        for scope in CATALOGUE {
            assert!(!scope.label.is_empty(), "{} has no label", scope.id);
            assert!(
                scope.label.len() > 10,
                "{} has a label too short to explain anything",
                scope.id,
            );
        }
    }

    /// The password scope MUST carry its caution.
    ///
    /// Without it the consent screen would imply a limit the code does not
    /// enforce, which is worse than no screen: it buys agreement with a
    /// promise we cannot keep.
    #[test]
    fn filling_passwords_admits_its_reach() {
        let fill = find("sites.fill").expect("the scope exists");
        assert!(!fill.caution.is_empty(), "it carries no caution");
        assert!(fill.caution.contains("every login"), "{}", fill.caution);
    }

    #[test]
    fn an_unknown_scope_is_dropped_and_the_rest_survives() {
        let asked = vec![
            "sites.list".to_string(),
            "sites.everything".to_string(),
            "sites.list".to_string(),
        ];
        assert_eq!(clean(&asked), vec!["sites.list".to_string()]);
    }

    #[test]
    fn a_grant_only_allows_what_it_holds() {
        let grant = Grant {
            scopes: vec!["sites.list".into()],
        };
        assert!(grant.allows("sites.list"));
        assert!(!grant.allows("sites.fill"));
    }
}
