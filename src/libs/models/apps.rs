use serde::{Deserialize, Serialize};

/// What kind of client an application is.
///
/// Text, not an enum variant, for the usual reason: a value written to disk
/// has to survive a build that does not know it. An unknown kind still shows
/// in the list, as itself.
pub const KIND_BROWSER: &str = "browser";
pub const KIND_AI: &str = "ai";

/// An application the person authorized on this device.
///
/// Identity is the public key, and nothing else. Not a name it chose, not a
/// picture it sent: a hostile program would pick the same name and the same
/// picture as the real extension, and the person would approve believing it
/// was that one. What the pairing proves is CONTINUITY — this is the same
/// party you paired with — and on a local channel that is the most any
/// operating system allows, because the process that opens the channel is
/// always our own bridge.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct App {
    /// The public key, in hex. The identity.
    pub key: String,
    /// What the person calls it. Theirs to edit, never the application's.
    pub label: String,
    pub kind: String,
    /// Scope ids from `crate::permissions`.
    pub scopes: Vec<String>,
    /// Connections it may open, when it holds `servers.use`. Empty means
    /// none: holding the scope is not the same as being allowed a server.
    pub servers: Vec<AppServer>,
    pub paired_at: i64,
    pub last_seen_at: i64,
}

/// A server released to an application, and how often to ask.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct AppServer {
    pub connection_id: String,
    /// `true` asks before every command; `false` only when connecting.
    pub ask_every_command: bool,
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
}

impl AppsPayload {
    pub fn find(&self, key: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.key == key)
    }
}

impl App {
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.iter().any(|held| held == scope)
    }

    /// Whether a server is released, and whether every command is asked.
    ///
    /// Holding `servers.use` is necessary and not sufficient: the server has
    /// to be on the list too. That is what today's per-server release does,
    /// and a flat scope would have thrown it away.
    pub fn server(&self, connection_id: &str) -> Option<&AppServer> {
        if !self.allows(crate::permissions::SERVERS_USE) {
            return None;
        }
        self.servers
            .iter()
            .find(|server| server.connection_id == connection_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App {
            key: "ab12".into(),
            label: "Extension".into(),
            kind: KIND_BROWSER.into(),
            scopes: vec![crate::permissions::SERVERS_USE.into()],
            servers: vec![AppServer {
                connection_id: "c1".into(),
                ask_every_command: true,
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
        assert!(app.server("c1").is_none());
    }

    /// And the list without the scope must not either.
    #[test]
    fn the_list_without_the_scope_releases_nothing() {
        let mut app = app();
        app.scopes.clear();
        assert!(app.server("c1").is_none());
    }
}
