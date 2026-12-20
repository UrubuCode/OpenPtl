//! What has already been discovered about each server, remembered between sessions.
//!
//! Outside the vault, not inside: it is **derived** data — a new connection
//! rediscovers it in five seconds. Putting it in the vault would cost an entry in the mutation
//! log, which travels to the other devices, to keep something each
//! device obtains on its own.
//!
//! Outside `ConnectionProfile` for the usual reason: the local format is
//! positional, and one more field would invalidate every existing vault.
//!
//! The key is the connection id, which is a UUID. The clear file says
//! "the server with such an id runs Debian", and does not say which server that is — without
//! the vault, the id leads nowhere.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::constants::PLATFORMS_FILE_NAME;

type Known = BTreeMap<String, String>;

fn path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.config_dir().join(PLATFORMS_FILE_NAME))
}

/// Everything that is known. A missing or unreadable file counts as empty: it is a cache.
pub fn load() -> Known {
    let Some(path) = path() else {
        return Known::new();
    };

    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// What is known about a connection.
pub fn get(connection_id: &str) -> String {
    load().get(connection_id).cloned().unwrap_or_default()
}

/// Stores what was discovered.
///
/// An empty id or empty platform do not get stored: "I did not discover" is not a fact
/// worth occupying disk, and storing it would prevent a future attempt from correcting it.
pub fn remember(connection_id: &str, platform_id: &str) {
    if connection_id.is_empty() || platform_id.is_empty() {
        return;
    }

    let mut known = load();
    if known.get(connection_id).map(String::as_str) == Some(platform_id) {
        return;
    }

    known.insert(connection_id.to_string(), platform_id.to_string());
    let _ = write(&known);
}

/// Forgets a deleted connection, so the file does not grow forever.
pub fn forget(connection_id: &str) {
    let mut known = load();
    if known.remove(connection_id).is_some() {
        let _ = write(&known);
    }
}

fn write(known: &Known) -> anyhow::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec_pretty(known)?)?;
    Ok(())
}
