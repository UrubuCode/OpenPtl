//! The INI shape: sections, folders and the session line.
//!
//! A session line is `name=<flags>#<icon>#<type>%<host>%<port>%<user>%...#...`.
//! Only `<type>`, `<host>`, `<port>` and `<user>` are used, plus two fields that
//! say the session goes through a gateway or proxy. Everything else is ignored.

use super::{Found, Kind, Session, Skip, Skipped};

/// Field positions inside the `%`-separated group, from the community study of
/// the format (see the module doc of `mobaxterm`). SSH and SFTP agree on 0..=3.
const TYPE: usize = 0;
const HOST: usize = 1;
const PORT: usize = 2;
const USER: usize = 3;
/// SSH only: gateway host list, and proxy type.
const SSH_GATEWAY: usize = 8;
const SSH_PROXY: usize = 19;
/// SFTP only: proxy type.
const SFTP_PROXY: usize = 10;

const SSH_TYPE: &str = "0";
const SFTP_TYPE: &str = "7";
/// Shown by MobaXterm when no login was set on the session.
const DEFAULT_USER: &str = "<default>";

pub fn is_bookmark_header(line: &str) -> bool {
    section_name(line).is_some_and(is_bookmark_section)
}

fn section_name(line: &str) -> Option<&str> {
    let line = line.trim();
    line.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

fn is_bookmark_section(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "bookmarks"
        || name
            .strip_prefix("bookmarks_")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Reads the bookmark sections and nothing else.
pub fn parse(text: &str) -> Found {
    let mut found = Found::default();
    let mut in_bookmarks = false;
    let mut folder: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(name) = section_name(line) {
            in_bookmarks = is_bookmark_section(name);
            folder = Vec::new();
            continue;
        }
        if !in_bookmarks {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            found.skipped.push(skipped(line, Skip::Malformed));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key.to_ascii_lowercase().as_str() {
            "subrep" => {
                folder = folder_path(value);
                if !folder.is_empty() {
                    found.folders.push(folder.clone());
                }
            }
            "imgnum" => {}
            _ => match session(key, value, &folder) {
                Ok(session) => found.sessions.push(session),
                Err(reason) => found.skipped.push(skipped(key, reason)),
            },
        }
    }
    found
}

fn skipped(name: &str, reason: Skip) -> Skipped {
    // A line without `=` has no name; it is cut so that a long one stays short.
    Skipped {
        name: name.chars().take(80).collect(),
        reason,
    }
}

/// `Prod\Web` is two levels. The first section's empty value is the root.
fn folder_path(value: &str) -> Vec<String> {
    value
        .split('\\')
        .map(str::trim)
        .filter(|part| !part.is_empty() && !part.chars().any(char::is_control))
        .map(str::to_owned)
        .collect()
}

fn session(name: &str, value: &str, folder: &[String]) -> Result<Session, Skip> {
    if name.is_empty() {
        return Err(Skip::Malformed);
    }
    let parts: Vec<&str> = value.split('#').collect();
    // flags # icon # fields ...  The icon is a number; anything else means the
    // line is not laid out the way this reader knows.
    if parts.len() < 3 || parts[1].trim().parse::<u32>().is_err() {
        return Err(Skip::Malformed);
    }
    let fields: Vec<&str> = parts[2].split('%').map(str::trim).collect();
    let at = |index: usize| fields.get(index).copied().unwrap_or_default();
    let (kind, routed) = match at(TYPE) {
        SSH_TYPE => (
            Kind::Ssh,
            !at(SSH_GATEWAY).is_empty() || proxied(at(SSH_PROXY)),
        ),
        SFTP_TYPE => (Kind::Sftp, proxied(at(SFTP_PROXY))),
        other => return Err(Skip::UnsupportedType(other.chars().take(8).collect())),
    };
    let host = at(HOST);
    if host.is_empty() || host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Skip::MissingHost);
    }
    let port = match at(PORT) {
        "" => 22,
        text => text
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or(Skip::InvalidPort)?,
    };
    Ok(Session {
        name: name.to_owned(),
        folder: folder.to_vec(),
        kind,
        host: host.to_owned(),
        port,
        user: user(at(USER)),
        routed,
    })
}

fn proxied(kind: &str) -> bool {
    !matches!(kind, "" | "0")
}

fn user(value: &str) -> Option<String> {
    let value = value.replace("__PERCENT__", "%").replace("__DIEZE__", "#");
    Some(value.trim().to_owned())
        .filter(|user| !user.is_empty() && user != DEFAULT_USER)
        .filter(|user| !user.chars().any(char::is_control))
}
