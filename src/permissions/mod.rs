//! What an application may ask the vault for.
//!
//! One vocabulary for every client. The browser extension and the AI each
//! invented their own: the extension is all-or-nothing once paired, and the
//! AI has a single global switch plus a list of servers. A third client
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
//! # Two tables, not one exploded one
//!
//! A scope names a ceiling for the whole vault. **Which** connections an
//! application may use is a second table, the release list in `App`, and
//! the two meet with an intersection: see [`Grant::reaches`] and
//! `App::may`.
//!
//! The id never carries an instance. `connections.ssh.exec on <id>` as a
//! scope string would explode the grant into a cross product, leave orphan
//! strings behind when the connection is deleted — which [`clean`] then
//! drops in silence — and give the consent screen a list it cannot
//! enumerate.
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
//! know it. An unknown scope is refused, never guessed — but a RENAMED one
//! is mapped first, by `migrate`, because dropping it would empty a grant
//! the person made.

mod catalogue;
mod migrate;

#[cfg(test)]
mod tests;

pub use catalogue::*;
pub use migrate::migrate;

use serde::{Deserialize, Serialize};

/// The heading a scope sits under on the consent screen.
///
/// The screen never shows a flat list: it groups by this, and within a
/// group by what the tick actually does. A column of sixteen sentences is
/// read by nobody, which is the same as not asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Vaults,
    Connections,
    Ssh,
    Sftp,
    Websites,
    Passkeys,
}

impl Group {
    /// The heading, in English, for `lang::tr` to translate where drawn.
    pub fn heading(self) -> &'static str {
        match self {
            Group::Vaults => "Vaults",
            Group::Connections => "Connections",
            Group::Ssh => "Running commands",
            Group::Sftp => "Files on a server",
            Group::Websites => "Logins",
            Group::Passkeys => "Passkeys",
        }
    }

    /// Stable text for a callback to carry. The heading is translated, so
    /// it must never be what crosses a boundary.
    pub fn id(self) -> &'static str {
        match self {
            Group::Vaults => "vaults",
            Group::Connections => "connections",
            Group::Ssh => "ssh",
            Group::Sftp => "sftp",
            Group::Websites => "websites",
            Group::Passkeys => "passkeys",
        }
    }
}

/// What a scope can be narrowed by, one instance at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Per {
    /// Held for the vault or not at all.
    Nothing,
    /// May be given on some released connections and withheld on others.
    Connection,
}

/// A named permission an application may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// Stable text. Never change one that has shipped — rename it in
    /// `migrate` instead.
    pub id: &'static str,
    pub group: Group,
    pub per: Per,
    /// What the consent screen says. Written for the person, not for us:
    /// it has to be true even when it is unflattering.
    pub label: &'static str,
    /// Why it is uncomfortable, when it is. Empty when it is not.
    pub caution: &'static str,
}

pub fn find(id: &str) -> Option<&'static Scope> {
    CATALOGUE.iter().find(|scope| scope.id == id)
}

/// Whether holding `held` is enough for `wanted`.
///
/// Equality, plus the one covering rule in `COVERS`. Deliberately not
/// transitive and deliberately not a tree walk: with four pairs, a closure
/// would be machinery standing in for a table anyone can read.
pub fn reaches(held: &str, wanted: &str) -> bool {
    held == wanted
        || COVERS
            .iter()
            .any(|(by, over)| *by == held && *over == wanted)
}

/// Keeps only the scopes this build knows.
///
/// An unknown id is dropped rather than refused: it comes from a newer
/// device with a bigger catalogue, and losing the whole grant over one
/// unknown line would be worse than losing the line.
///
/// Call [`migrate`] BEFORE this, never after. This function cannot tell a
/// renamed id from an invented one.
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
    /// Showing a password in full, rather than filling it into a form.
    /// Filling puts it where the person can see what received it; revealing
    /// hands the characters to the caller.
    RevealLogin,
    /// Deleting something past the bin, where nothing brings it back.
    DeleteForGood,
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
    // The load-bearing condition under the typed input routes. The moment
    // raw bytes can be written to a session, a mouse report and a shell
    // line are the same request, and every finer scope over a terminal is
    // decoration.
    "raw bytes written to the input of a session",
    // A picture or a dump of a terminal the PERSON opened. An application
    // may read the sessions it opened itself and no others; the alternative
    // is screen capture of somebody's work.
    "what is on a terminal the person opened",
    // OpenPtl never opens a local path an application names. Bytes cross
    // the channel; the bridge does its own local reading and writing.
    "a file on this computer named by the application",
];

/// What an application was granted, for the vault.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Grant {
    pub scopes: Vec<String>,
}

impl Grant {
    /// Whether the grant reaches a scope, covering rule included.
    pub fn reaches(&self, scope: &str) -> bool {
        self.scopes.iter().any(|held| reaches(held, scope))
    }

    /// Exact holding, with no covering rule.
    ///
    /// For the window, which must show what was ticked and not what it
    /// implies: a person who never ticked "download files" should not find
    /// it ticked because they allowed commands.
    pub fn holds(&self, scope: &str) -> bool {
        self.scopes.iter().any(|held| held == scope)
    }
}

/// Whether any of these scopes does anything over a connection.
///
/// The window uses it to say that a release does nothing yet: a server
/// released to an application that cannot run a command, move a file or
/// even list one is a switch with nothing behind it, and the person has
/// to be told rather than have the switch quietly undone.
pub fn touches_a_connection(scopes: &[String]) -> bool {
    scopes.iter().any(|held| {
        find(held)
            .map(|scope| scope.per == Per::Connection)
            .unwrap_or(false)
    })
}

/// Every scope under one heading, by the heading's stable id.
///
/// Used by the "full access" switch, which ticks the leaves that exist
/// TODAY. It is not a way to hold the parent: a leaf added by a later
/// version arrives off, which is the whole reason only leaves are ids.
pub fn in_group(id: &str) -> Vec<&'static str> {
    CATALOGUE
        .iter()
        .filter(|scope| scope.group.id() == id)
        .map(|scope| scope.id)
        .collect()
}

#[cfg(test)]
mod group_tests {
    use super::*;

    #[test]
    fn every_group_id_is_unique_and_reaches_its_scopes() {
        let mut seen = std::collections::BTreeSet::new();
        for scope in CATALOGUE {
            let id = scope.group.id();
            seen.insert(id);
            assert!(
                in_group(id).contains(&scope.id),
                "{} is not listed under {id}",
                scope.id,
            );
        }
        for id in seen {
            assert!(!in_group(id).is_empty(), "{id} has no scopes");
        }
    }

    /// The switch must not become a way to hold the parent. Granting a
    /// whole group is granting the leaves, so a leaf added later is off.
    #[test]
    fn a_group_is_its_leaves_and_not_an_id_of_its_own() {
        for id in ["vaults", "connections", "ssh", "sftp"] {
            assert!(find(id).is_none(), "{id} must not be a grantable scope");
        }
    }
}
