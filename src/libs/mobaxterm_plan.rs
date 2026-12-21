//! What a MobaXterm import adds to the vault. It only adds.
//!
//! **"Already there"** is host (case-insensitive) + port + user, the same
//! identity the Termius import uses. The name is not part of it: people rename
//! connections, and the same server under two names is still a duplicate. A
//! session with no user in the file (MobaXterm's own default login) matches any
//! user at that host and port, because adding it could duplicate a connection
//! we cannot tell apart. A session that matches is never touched: not renamed,
//! not moved, not completed.
//!
//! No credential is ever created here: the reader does not read passwords.

use std::collections::{HashMap, HashSet};

use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::mobaxterm::{Found, Kind, Skipped};
use crate::libs::models::{ConnectionProfile, ConnectionProtocol, Group, Placement};
use crate::libs::vault::Additions;

/// A session as the preview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedSession {
    /// With the folder in front: `Clients / Shop`.
    pub name: String,
    pub host: String,
    pub port: u16,
    /// Empty when the file names no user.
    pub user: String,
    /// It opens SFTP only.
    pub sftp_only: bool,
    /// Goes through a gateway or proxy that is not imported.
    pub routed: bool,
    /// There is already a connection like it, or an earlier line of the file.
    pub repeated: bool,
}

pub struct MobaPlan {
    pub additions: Additions,
    pub sessions: Vec<PlannedSession>,
    pub skipped: Vec<Skipped>,
    pub new_folders: usize,
    /// Sessions plus skipped lines: the "M" of "N of M".
    pub total: usize,
}

struct Folders<'a> {
    tree: &'a GroupTree,
    made: HashMap<(String, String), String>,
    new: Vec<Group>,
}

impl Folders<'_> {
    fn at(&mut self, path: &[String]) -> String {
        let mut parent = ROOT.to_string();
        for name in path {
            let place = (parent.clone(), name.to_lowercase());
            let known = self.tree.find(&parent, name).map(|group| group.id.clone());
            parent = match known.or_else(|| self.made.get(&place).cloned()) {
                Some(id) => id,
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    self.new.push(Group {
                        id: id.clone(),
                        name: name.clone(),
                        parent_id: parent,
                        created_at: chrono::Utc::now().timestamp(),
                        // MobaXterm folders carry no colour or icon we read.
                        ..Group::default()
                    });
                    self.made.insert(place, id.clone());
                    id
                }
            };
        }
        parent
    }
}

pub fn plan(found: Found, connections: &[ConnectionProfile], groups: &GroupTree) -> MobaPlan {
    let total = found.total();
    let mut folders = Folders {
        tree: groups,
        made: HashMap::new(),
        new: Vec::new(),
    };
    let mut additions = Additions::default();
    let spot = |host: &str, port: u16| (host.trim().to_lowercase(), port);
    let mut known: HashMap<(String, u16), HashSet<String>> = HashMap::new();
    for item in connections {
        let users = known.entry(spot(&item.host, item.port)).or_default();
        users.insert(item.username.trim().to_string());
    }
    let mut sessions = Vec::new();
    for session in found.sessions {
        let user = session.user.clone().unwrap_or_default();
        let key = spot(&session.host, session.port);
        let users = known.entry(key).or_default();
        let repeated = if session.user.is_none() {
            !users.is_empty()
        } else {
            users.contains(user.trim())
        };
        // Later lines of the file count as already there too.
        users.insert(user.trim().to_string());
        let name = session.folder.iter().chain([&session.name]);
        sessions.push(PlannedSession {
            name: name.cloned().collect::<Vec<_>>().join(" / "),
            host: session.host.clone(),
            port: session.port,
            user: user.clone(),
            sftp_only: session.kind == Kind::Sftp,
            routed: session.routed,
            repeated,
        });
        if repeated {
            continue;
        }
        let id = uuid::Uuid::new_v4().to_string();
        if !session.folder.is_empty() {
            additions.places.push(Placement {
                id: id.clone(),
                group_id: folders.at(&session.folder),
            });
        }
        additions.connections.push(ConnectionProfile {
            id,
            name: session.name,
            host: session.host,
            port: session.port,
            username: user,
            protocols: match session.kind {
                Kind::Ssh => vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp],
                Kind::Sftp => vec![ConnectionProtocol::Sftp],
            },
            ..ConnectionProfile::default()
        });
    }
    // Folders that hold nothing are in the file too.
    for path in &found.folders {
        folders.at(path);
    }
    let new_folders = folders.new.len();
    additions.groups = folders.new;
    MobaPlan {
        additions,
        sessions,
        skipped: found.skipped,
        new_folders,
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::mobaxterm::Session;

    fn session(name: &str, host: &str, user: Option<&str>, folder: &[&str]) -> Session {
        Session {
            name: name.into(),
            folder: folder.iter().map(|part| part.to_string()).collect(),
            kind: Kind::Ssh,
            host: host.into(),
            port: 22,
            user: user.map(str::to_string),
            routed: false,
        }
    }

    fn vault_item(host: &str, user: &str) -> ConnectionProfile {
        ConnectionProfile {
            id: "old".into(),
            host: host.into(),
            port: 22,
            username: user.into(),
            ..ConnectionProfile::default()
        }
    }

    #[test]
    fn existing_and_repeated_sessions_are_not_added() {
        let found = Found {
            sessions: vec![
                session("a", "Web.example", Some("root"), &["Prod"]),
                session("b", "db.example", Some("root"), &["Prod", "Db"]),
                session("c", "db.example", Some("root"), &[]),
                session("d", "app.example", None, &[]),
            ],
            folders: vec![vec!["Empty".into()]],
            skipped: Vec::new(),
        };
        let existing = [
            vault_item("web.example", "root"),
            vault_item("app.example", "x"),
        ];
        let plan = plan(found, &existing, &GroupTree::default());
        let repeated: Vec<_> = plan.sessions.iter().map(|item| item.repeated).collect();
        assert_eq!(repeated, [true, false, true, true]);
        assert_eq!(plan.additions.connections.len(), 1);
        // Prod and Db (for the one new session) and the empty one.
        assert_eq!(plan.new_folders, 3);
        assert!(plan.additions.connections[0].password.is_none());
    }
}
