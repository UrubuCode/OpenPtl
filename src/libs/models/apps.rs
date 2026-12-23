use serde::{Deserialize, Serialize};

use crate::permissions::{self, Grant, Per};

/// What kind of client an application is.
///
/// Text, not an enum variant, for the usual reason: a value written to disk
/// has to survive a build that does not know it. An unknown kind still shows
/// in the list, as itself.
pub const KIND_BROWSER: &str = "browser";

/// Identity of the bridge that ships with OpenPtl.
///
/// Not hex, on purpose: a proved public key is always hex, so this can
/// never collide with one, and a program cannot claim it by sending it --
/// it is written by the application, only after the operating system said
/// the peer is this very executable.
pub const BUILTIN_MCP_KEY: &str = "builtin:mcp";

/// The built-in MCP bridge. Stored as `ai` before the area became
/// Applications; `normalise_kind` maps the old value so a vault written by
/// an earlier build still shows one entry and not two.
pub const KIND_MCP: &str = "mcp";
pub const KIND_AI: &str = "ai";

/// The kind as this build names it.
pub fn normalise_kind(kind: &str) -> &str {
    if kind == KIND_AI {
        KIND_MCP
    } else {
        kind
    }
}

/// An application the person authorized on this device.
///
/// Identity is the public key, and nothing else. Not a name it chose, not a
/// picture it sent: a hostile program would pick the same name and the same
/// picture as the real extension, and the person would approve believing it
/// was that one. What the pairing proves is CONTINUITY — this is the same
/// party you paired with — and on a local channel that is the most any
/// operating system allows, because the process that opens the channel is
/// always our own bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct App {
    /// The public key, in hex. The identity.
    pub key: String,
    /// What the person calls it. Theirs to edit, never the application's.
    pub label: String,
    pub kind: String,
    /// Scope ids from `crate::permissions`. The ceiling, for the vault.
    pub scopes: Vec<String>,
    /// Connections it may use, and how much of the ceiling each one gets.
    /// Empty means none: holding a scope is not being allowed a server.
    pub servers: Vec<AppServer>,
    pub paired_at: i64,
    pub last_seen_at: i64,
    /// When the grant stops working, in epoch seconds. `0` is forever.
    ///
    /// The default is a WINDOW and not forever, because an application
    /// that may ask at any hour of any day is one nobody is watching. It
    /// bounds both sides of the same thing: what it may reach, and for how
    /// long it may keep asking.
    #[serde(default)]
    pub allowed_until: i64,
    /// Turned off without being forgotten.
    ///
    /// `default = "yes"` and not the plain `bool` default: `#[serde(default)]`
    /// on the struct would read every record written before this field as
    /// DISABLED, and an update would silently switch off every application
    /// the person had approved.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Hand-written, and not derived: a derived one would make `enabled`
/// false, so every `App::default()` in the code would build an
/// application that is off before anyone decided that.
impl Default for App {
    fn default() -> Self {
        App {
            key: String::new(),
            label: String::new(),
            kind: String::new(),
            scopes: Vec::new(),
            servers: Vec::new(),
            paired_at: 0,
            last_seen_at: 0,
            allowed_until: 0,
            enabled: true,
        }
    }
}

/// A server released to an application, and how much of the grant it gets.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct AppServer {
    pub connection_id: String,
    /// `true` asks before every command; `false` only when connecting.
    pub ask_every_command: bool,
    /// The subset of the application's scopes allowed on THIS connection.
    ///
    /// Empty means "everything the grant allows", which is what every row
    /// written before this field existed meant. Narrowing is the point:
    /// commands on staging, read-only on production.
    ///
    /// It can only ever take away. See [`App::may`].
    pub scopes: Vec<String>,
    /// Where this connection pointed when it was released.
    ///
    /// A release follows an id, and the address behind an id can change --
    /// by the person editing it, or by a batch arriving from another
    /// device. Without this, a release quietly follows the connection to
    /// wherever it now points, which is how a credential approved for one
    /// host ends up used against another.
    pub pinned: Pinned,
}

/// Host, port and user at the moment of release.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Pinned {
    pub address: String,
    pub port: u16,
    pub username: String,
}

impl Pinned {
    /// Whether the connection still points where it did when released.
    ///
    /// An empty pin matches anything: rows written before the field existed
    /// have nothing to compare, and refusing them would revoke every
    /// release the person already made.
    pub fn still_matches(&self, address: &str, port: u16, username: &str) -> bool {
        if self.address.is_empty() {
            return true;
        }
        self.address == address && self.port == port && self.username == username
    }
}

/// Contents of `apps.bin`.
///
/// Encrypted JSON, not positional bincode, and that is a decision rather
/// than a habit: the scope list is going to grow, and with a positional
/// format every new field would mean another file. JSON with
/// `#[serde(default)]` absorbs a field it does not know.
///
/// It does not go into the mutation log. Authorizing an application here
/// must not authorize it on the other devices — the person approved a
/// program on THIS machine. That also keeps `MUTATION_SCHEMA_VERSION`
/// where it is.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct AppsPayload {
    pub version: u32,
    pub apps: Vec<App>,
    /// Codes made and not yet spent. They live here and not in a file
    /// of their own because they are part of the same decision: an
    /// entry exists from the moment its code is made, so the person can
    /// set its permissions before the program has ever run.
    pub pending: Vec<crate::libs::models::Enrolment>,
}

impl AppsPayload {
    pub fn find(&self, key: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.key == key)
    }
}

impl App {
    /// The vault-wide ceiling, covering rule included, at this moment.
    pub fn allows(&self, scope: &str) -> bool {
        self.allows_at(chrono::Utc::now().timestamp(), scope)
    }

    /// The same question against a given moment.
    ///
    /// Separated so a test can state what happens at the edge of the
    /// window without sleeping, and so the clock is read in exactly one
    /// place.
    pub fn allows_at(&self, now: i64, scope: &str) -> bool {
        // A switched-off or lapsed application reaches nothing. Checked
        // here, in the one place every route and every release goes
        // through, so neither can be forgotten by a caller.
        self.active_at(now) && self.grant().reaches(scope)
    }

    /// Switched on, and still inside its window.
    pub fn active_at(&self, now: i64) -> bool {
        self.enabled && (self.allowed_until == 0 || now < self.allowed_until)
    }

    pub fn active(&self) -> bool {
        self.active_at(chrono::Utc::now().timestamp())
    }

    fn grant(&self) -> Grant {
        Grant {
            scopes: self.scopes.clone(),
        }
    }

    /// Whether a server is released, and whether every command is asked.
    ///
    /// Holding a connection scope is necessary and not sufficient: the
    /// server has to be on the list too. A flat scope would have thrown
    /// that away.
    pub fn server(&self, connection_id: &str) -> Option<&AppServer> {
        self.servers
            .iter()
            .find(|server| server.connection_id == connection_id)
    }

    /// Whether this application may do `scope` **on this connection**.
    ///
    /// The whole rule, in one place:
    ///
    /// > effective = the vault-wide grant ∩ the connection's row
    ///
    /// The row only ever narrows. It cannot grant what the grant does not
    /// hold, because a row is written next to a release and a grant is
    /// written on the consent screen — only one of those is the moment the
    /// person decided what this program may reach.
    pub fn may(&self, connection_id: &str, scope: &str) -> bool {
        if !self.allows(scope) {
            return false;
        }
        let Some(server) = self.server(connection_id) else {
            return false;
        };
        // A scope that is not narrowed per connection is settled by the
        // grant alone; the row has nothing to say about it.
        if permissions::find(scope).map(|found| found.per) != Some(Per::Connection) {
            return true;
        }
        if server.scopes.is_empty() {
            return true;
        }
        server
            .scopes
            .iter()
            .any(|held| permissions::reaches(held, scope))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{SFTP_READ, SFTP_WRITE, SSH_EXEC};

    fn app() -> App {
        App {
            key: "ab12".into(),
            label: "Extension".into(),
            kind: KIND_BROWSER.into(),
            scopes: vec![SSH_EXEC.into()],
            servers: vec![AppServer {
                connection_id: "c1".into(),
                ask_every_command: true,
                ..AppServer::default()
            }],
            ..App::default()
        }
    }

    #[test]
    fn a_released_server_is_found() {
        assert!(app().server("c1").is_some());
        assert!(app().server("c2").is_none(), "not released");
    }

    /// The scope alone must not release a server.
    #[test]
    fn the_scope_without_the_list_releases_nothing() {
        let mut app = app();
        app.servers.clear();
        assert!(!app.may("c1", SSH_EXEC));
    }

    /// And the list without the scope must not either.
    #[test]
    fn the_list_without_the_scope_releases_nothing() {
        let mut app = app();
        app.scopes.clear();
        assert!(!app.may("c1", SSH_EXEC));
    }

    /// An empty row means "whatever the grant allows", which is what every
    /// row written before the field existed meant.
    #[test]
    fn an_empty_row_does_not_narrow() {
        assert!(app().may("c1", SSH_EXEC));
        assert!(app().may("c1", SFTP_READ), "through the covering rule");
    }

    /// The case the whole design exists for: commands on one, read-only on
    /// the other, from a single grant.
    #[test]
    fn a_row_narrows_the_grant_on_that_connection_only() {
        let mut app = app();
        app.servers.push(AppServer {
            connection_id: "production".into(),
            scopes: vec![SFTP_READ.into()],
            ..AppServer::default()
        });

        assert!(app.may("c1", SSH_EXEC), "staging keeps commands");
        assert!(!app.may("production", SSH_EXEC), "production must not");
        assert!(app.may("production", SFTP_READ));
        assert!(!app.may("production", SFTP_WRITE));
    }

    /// A row must never be a way to hand out what was never granted.
    #[test]
    fn a_row_cannot_widen_beyond_the_grant() {
        let mut app = app();
        app.scopes = vec![SFTP_READ.into()];
        app.servers = vec![AppServer {
            connection_id: "c1".into(),
            scopes: vec![SSH_EXEC.into()],
            ..AppServer::default()
        }];
        assert!(!app.may("c1", SSH_EXEC), "the grant never held it");
        assert!(app.may("c1", SFTP_READ));
    }

    /// An empty pin matches, or every release made before the field
    /// existed would be revoked by an update.
    #[test]
    fn a_pin_that_was_never_written_matches_anything() {
        assert!(Pinned::default().still_matches("10.0.0.1", 22, "root"));
    }

    #[test]
    fn a_pin_stops_following_a_connection_that_moved() {
        let pinned = Pinned {
            address: "10.0.0.1".into(),
            port: 22,
            username: "root".into(),
        };
        assert!(pinned.still_matches("10.0.0.1", 22, "root"));
        assert!(
            !pinned.still_matches("10.0.0.2", 22, "root"),
            "another host"
        );
        assert!(
            !pinned.still_matches("10.0.0.1", 2222, "root"),
            "another port"
        );
        assert!(
            !pinned.still_matches("10.0.0.1", 22, "deploy"),
            "another user"
        );
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use crate::permissions::SSH_EXEC;

    fn granted(allowed_until: i64) -> App {
        App {
            key: "ab12".into(),
            scopes: vec![SSH_EXEC.into()],
            allowed_until,
            ..App::default()
        }
    }

    /// Zero is forever, and it has to be: every record written before the
    /// field existed has zero in it, and reading those as "expired in 1970"
    /// would revoke every grant on the machine at once.
    #[test]
    fn a_grant_with_no_window_never_lapses() {
        let app = granted(0);
        assert!(app.allows_at(0, SSH_EXEC));
        assert!(app.allows_at(i64::MAX, SSH_EXEC));
    }

    #[test]
    fn a_grant_stops_at_the_end_of_its_window() {
        let app = granted(1_000);
        assert!(app.allows_at(999, SSH_EXEC));
        assert!(!app.allows_at(1_000, SSH_EXEC), "the edge is already out");
        assert!(!app.allows_at(1_001, SSH_EXEC));
    }

    /// The window bounds the release too, not only the scope: otherwise a
    /// lapsed application would still be able to open a connection.
    #[test]
    fn a_lapsed_grant_releases_no_connection() {
        // A real timestamp, because `may` reads the real clock: there is
        // no `may_at`, and a window in the past would make the first half
        // of this test pass for the wrong reason.
        let mut app = granted(i64::MAX);
        app.servers = vec![AppServer {
            connection_id: "c1".into(),
            ..AppServer::default()
        }];
        assert!(app.may("c1", SSH_EXEC), "inside the window");
        app.allowed_until = 1;
        assert!(!app.may("c1", SSH_EXEC), "outside it");
    }

    #[test]
    fn switched_off_beats_a_window_that_is_still_open() {
        let mut app = granted(i64::MAX);
        app.enabled = false;
        assert!(!app.allows_at(0, SSH_EXEC));
    }
}
