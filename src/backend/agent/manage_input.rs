//! What a `Change` is made of: the connection or folder it would produce, its
//! path and text checks, and the short strings the confirmation shows. Split
//! from `manage.rs` because none of it touches the vault's state or the
//! window; it only reads, validates and formats.

use super::manage::{Change, MAX_DEPTH, MAX_ITEMS, MAX_TEXT, NO_CONNECTION, NO_FOLDER};
use super::requests::Refusal;
use super::visible_command;
use crate::lang::{tr, tr_n};
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::models::{ConnectionProfile, ConnectionProtocol, Group};
use crate::libs::vault::VaultManager;

/// The connection as it would be, with the credential it already had.
pub(super) fn edited(vault: &VaultManager, change: &Change) -> Result<ConnectionProfile, Refusal> {
    let Change::SaveConnection {
        id,
        name,
        address,
        port,
        username,
        ..
    } = change
    else {
        return Err("Invalid request.".into());
    };
    let mut profile = match id {
        Some(id) => vault.profile_by_id(id).map_err(|_| NO_CONNECTION)?,
        None => ConnectionProfile {
            port: 22,
            protocols: vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp],
            ..ConnectionProfile::default()
        },
    };
    if let Some(host) = address {
        profile.host = clean(host)?;
    }
    if profile.host.is_empty() {
        return Err("The server address is missing.".into());
    }
    if let Some(name) = name {
        profile.name = clean(name)?;
    } else if profile.name.is_empty() {
        profile.name = profile.host.clone();
    }
    if let Some(user) = username {
        profile.username = clean(user)?;
    }
    match port {
        Some(0) => return Err("Invalid port.".into()),
        Some(port) => profile.port = *port,
        None => {}
    }
    Ok(profile)
}

/// The folder, as it would be.
pub(super) fn altered(tree: &GroupTree, change: &Change) -> Result<(String, Group), Refusal> {
    let Change::EditGroup {
        group,
        name,
        inside,
    } = change
    else {
        return Err("Invalid request.".into());
    };
    let id = folder_at(tree, &checked(group)?).ok_or(NO_FOLDER)?;
    let mut group = tree.get(&id).cloned().ok_or(NO_FOLDER)?;
    if let Some(name) = name {
        group.name = clean(name)?;
    }
    if let Some(parent) = inside {
        group.parent_id = match parent.as_slice() {
            [] => ROOT.into(),
            path => folder_at(tree, &checked(path)?).ok_or(NO_FOLDER)?,
        };
    }
    Ok((id, group))
}

pub(super) fn chosen(
    vault: &VaultManager,
    ids: &[String],
) -> Result<Vec<ConnectionProfile>, Refusal> {
    if ids.is_empty() || ids.len() > MAX_ITEMS {
        return Err(Refusal(format!("Give from 1 to {MAX_ITEMS} connections.")));
    }
    let find = |id: &String| vault.profile_by_id(id).map_err(|_| NO_CONNECTION.into());
    ids.iter().map(find).collect()
}

/// `None` at the root or if some part does not exist.
pub(super) fn folder_at(tree: &GroupTree, path: &[String]) -> Option<String> {
    let mut at = None;
    for name in path {
        let parent = at.as_deref().unwrap_or(ROOT);
        at = Some(tree.find(parent, name)?.id.clone());
    }
    at
}

pub(super) fn checked(path: &[String]) -> Result<Vec<String>, Refusal> {
    if path.len() > MAX_DEPTH {
        return Err("Too many folders, one inside another.".into());
    }
    path.iter().map(|name| clean(name)).collect()
}

pub(super) fn clean(text: &str) -> Result<String, Refusal> {
    let text = text.trim();
    let sound = !text.is_empty() && text.chars().count() <= MAX_TEXT;
    if !sound || text.chars().any(char::is_control) {
        return Err("There is a text that is empty, too long or has invalid characters.".into());
    }
    Ok(text.to_string())
}

pub(super) fn moves_away(before: &ConnectionProfile, after: &ConnectionProfile) -> bool {
    (&before.host, before.port, &before.username) != (&after.host, after.port, &after.username)
}

pub(super) fn has_credential(item: &ConnectionProfile) -> bool {
    item.password.is_some() || item.private_key.is_some() || item.keychain_id.is_some()
}

/// Names can carry characters that fool whoever reads.
pub(super) fn shown(text: &str) -> String {
    visible_command(text)
}

pub(super) fn value(text: &str) -> String {
    match text {
        "" => tr("(none)"),
        text => shown(text),
    }
}

pub(super) fn counted(total: usize) -> String {
    tr_n("{n} connection", "{n} connections", total as i64)
}
