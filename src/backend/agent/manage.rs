//! The AI organizing the connections: create, edit, move, delete and import.
//!
//! It has its own permission, off at the start, and every change is confirmed
//! in the window with the list of what changes. Passwords and keys neither
//! enter nor leave through here.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;

use super::connections::Stop;
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{describe, Answer, Client, Refusal};
use super::{visible_command, AgentLink};
use crate::backend::termius;
use crate::lang::{tr, tr_args, tr_n};
use crate::libs::cancel::CancelToken;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::models::{ConnectionProfile, ConnectionProtocol, Group};
use crate::libs::vault::VaultManager;

const OFF: &str =
    "Organizing connections is not allowed for the AI. The user turns it on in the AI \
                   page of OpenPtl.";
const CHANGED: &str =
    "The connections changed while the user was answering. Nothing was done: list \
                       them again.";
const NO_CONNECTION: &str = "The connection does not exist. Use list_connections.";
const NO_FOLDER: &str = "The folder does not exist. Use list_connections.";
const MAX_ITEMS: usize = 500;
const MAX_TEXT: usize = 200;
const MAX_DEPTH: usize = 8;

/// Folders come as a path, from the root inward. Empty is the root.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Change {
    /// With no `id`, creates. Whatever is absent stays as it is.
    SaveConnection {
        id: Option<String>,
        name: Option<String>,
        address: Option<String>,
        port: Option<u16>,
        username: Option<String>,
        group: Option<Vec<String>>,
    },
    MoveConnections {
        connections: Vec<String>,
        group: Vec<String>,
    },
    DeleteConnections {
        connections: Vec<String>,
    },
    CreateGroup {
        group: Vec<String>,
    },
    EditGroup {
        group: Vec<String>,
        name: Option<String>,
        inside: Option<Vec<String>>,
    },
    DeleteGroup {
        group: Vec<String>,
    },
    ClearConnections,
}

/// What the user reads before allowing.
#[derive(PartialEq, Eq)]
struct Proposal {
    title: String,
    detail: String,
    destructive: bool,
}

impl AgentLink {
    fn manage_gate(&self) -> Result<CancelToken, Refusal> {
        let (_, signal) = self.gate()?;
        if !self.vault()?.agent_manage()? {
            return Err(OFF.into());
        }
        Ok(signal)
    }

    /// All the connections, released or not, and the folders. No secret: only
    /// whether there is one.
    pub(super) fn overview(&self) -> Answer {
        self.manage_gate()?;
        let vault = self.vault()?;
        let (tree, access) = (vault.group_tree()?, vault.agent_access()?);
        let mut connections = Vec::new();
        for listed in vault.connections_list()? {
            let item = vault.profile_by_id(&listed.id)?;
            connections.push(json!({
                "id": item.id,
                "name": item.name,
                "address": item.host,
                "port": item.port,
                "username": item.username,
                "group": tree.label(tree.group_of(&item.id)),
                "credential": has_credential(&item),
                "released": access.mode_of(&item.id).is_some(),
            }));
        }
        let folders: Vec<String> = tree.all().iter().map(|g| tree.label(&g.id)).collect();
        Ok(json!({ "connections": connections, "groups": folders }))
    }

    pub(super) async fn change(
        &self,
        client: &Client,
        change: Change,
        call: CancelToken,
    ) -> Answer {
        let signal = self.manage_gate()?;
        let asked = propose(&*self.vault()?, &change)?;
        let work = async {
            let mut vault = self.vault()?;
            // The yes covers what was on the screen.
            if propose(&vault, &change)? != asked {
                return Err(CHANGED.into());
            }
            apply(&mut vault, &change)
        };
        self.confirmed(client, &asked, signal, call, work).await
    }

    pub(super) async fn import_termius(&self, client: &Client, call: CancelToken) -> Answer {
        let signal = self.manage_gate()?;
        let vault = Arc::clone(&self.vault);
        let reading = tokio::task::spawn_blocking(move || termius::preview(&vault));
        let summary = reading.await.map_err(anyhow::Error::from)??;
        if summary.nothing_new() {
            return Err("Nothing new: what is in Termius is already in the vault.".into());
        }
        let new = summary.hosts.iter().filter(|host| !host.repeated);
        let names = new.map(|host| format!("{}  ({})", shown(&host.name), shown(&host.address)));
        let asked = Proposal {
            title: tr("Import from Termius"),
            detail: format!(
                "{}\n\n{}",
                tr_args(
                    "{} connections, {} keys and {} new trusted servers; {} connections go into \
                     their folder and {} receive the missing credential.",
                    &[
                        &summary.new_hosts,
                        &summary.new_keys,
                        &summary.new_trusted,
                        &summary.organized,
                        &summary.completed
                    ]
                ),
                names.collect::<Vec<_>>().join("\n")
            ),
            destructive: false,
        };
        let vault = Arc::clone(&self.vault);
        let work = async move {
            let importing =
                tokio::task::spawn_blocking(move || termius::import_as_shown(&vault, &summary));
            let done = importing.await.map_err(anyhow::Error::from)??;
            Ok(json!({
                "connections": done.new_hosts,
                "keys": done.new_keys,
                "trusted": done.new_trusted,
                "organized": done.organized,
                "completed": done.completed,
            }))
        };
        self.confirmed(client, &asked, signal, call, work).await
    }

    async fn confirmed(
        &self,
        client: &Client,
        asked: &Proposal,
        vault: CancelToken,
        call: CancelToken,
        work: impl Future<Output = Answer>,
    ) -> Answer {
        let title = &asked.title;
        let event = self.activity.start(&vault, &client.agent, "Vault", title);
        let stop = Stop {
            call,
            access: self.cut_signal(),
            vault,
        };
        let kind = QuestionKind::Change {
            detail: asked.detail.clone(),
            destructive: asked.destructive,
        };
        let outcome = async {
            self.questions
                .ask(kind, title, &client.agent, ASK_LIMIT, &stop)
                .await?;
            // The permission may have gone away while the question was on screen.
            self.manage_gate()?;
            work.await
        }
        .await;
        match &outcome {
            Ok(_) => {
                self.changes.fetch_add(1, Ordering::Relaxed);
                self.activity.update(event, "done", &asked.detail);
                self.journal.info(format!("AI change: {title}"));
            }
            Err(refusal) => self.activity.update(event, refusal.reason(), &asked.detail),
        }
        outcome
    }
}

fn propose(vault: &VaultManager, change: &Change) -> Result<Proposal, Refusal> {
    let tree = vault.group_tree()?;
    let proposal = |title: String, detail: String, destructive| Proposal {
        title,
        detail,
        destructive,
    };
    let lines = |items: &[ConnectionProfile]| {
        let line = |item: &ConnectionProfile| match tree.label(tree.group_of(&item.id)) {
            folder if folder.is_empty() => shown(&describe(item)),
            folder => shown(&format!("{folder} / {}", describe(item))),
        };
        items.iter().map(line).collect::<Vec<_>>().join("\n")
    };
    Ok(match change {
        Change::SaveConnection { id, group, .. } => {
            let before = match id {
                Some(id) => Some(chosen(vault, std::slice::from_ref(id))?.remove(0)),
                None => None,
            };
            let after = edited(vault, change)?;
            let old_folder = before
                .as_ref()
                .map(|item| tree.label(tree.group_of(&item.id)));
            let new_folder = match group {
                Some(path) => checked(path)?.join(" / "),
                None => old_folder.clone().unwrap_or_default(),
            };
            let port = |item: &ConnectionProfile| item.port.to_string();
            let old = before.as_ref();
            let fields = [
                (tr("Name"), old.map(|b| b.name.clone()), after.name.clone()),
                (
                    tr("Address"),
                    old.map(|b| b.host.clone()),
                    after.host.clone(),
                ),
                (tr("Port"), old.map(port), port(&after)),
                (
                    tr("User"),
                    old.map(|b| b.username.clone()),
                    after.username.clone(),
                ),
                (tr("Folder"), old_folder, new_folder),
            ];
            let mut detail: Vec<String> = fields
                .iter()
                .filter(|(_, old, new)| old.as_ref() != Some(new))
                .map(|(name, old, new)| match old {
                    Some(old) => format!("{name}: {} → {}", value(old), value(new)),
                    None => format!("{name}: {}", value(new)),
                })
                .collect();
            if detail.is_empty() {
                return Err("Nothing would change in this connection.".into());
            }
            let Some(before) = before else {
                detail.push(tr("No password: you add it later, on the connection."));
                return Ok(proposal(tr("Create connection"), detail.join("\n"), false));
            };
            if moves_away(&before, &after) && has_credential(&before) {
                detail.push(format!(
                    "\n{}",
                    tr(
                        "The saved password or key will be used with this new destination. The \
                         connection stops being released to the AI."
                    )
                ));
            }
            let title = tr_args("Change {}", &[&shown(&before.name)]);
            proposal(title, detail.join("\n"), false)
        }
        Change::MoveConnections { connections, group } => {
            let items = chosen(vault, connections)?;
            let folder = value(&checked(group)?.join(" / "));
            let title = tr_args("Move {} to {}", &[&counted(items.len()), &folder]);
            proposal(title, lines(&items), false)
        }
        Change::DeleteConnections { connections } => {
            let items = chosen(vault, connections)?;
            let title = tr_args("Delete {}", &[&counted(items.len())]);
            proposal(title, lines(&items), true)
        }
        Change::CreateGroup { group } => {
            let path = checked(group)?;
            if folder_at(&tree, &path).is_some() {
                return Err("This folder already exists.".into());
            }
            proposal(tr("Create folder"), shown(&path.join(" / ")), false)
        }
        Change::EditGroup { group: path, .. } => {
            let (id, changed) = altered(&tree, change)?;
            let parent = tree.label(&changed.parent_id);
            let after = [parent.as_str(), &changed.name];
            let after = after.into_iter().filter(|part| !part.is_empty());
            let after = after.collect::<Vec<_>>().join(" / ");
            if after == tree.label(&id) {
                return Err("Nothing would change in this folder.".into());
            }
            let detail = format!("{} → {}", shown(&path.join(" / ")), shown(&after));
            proposal(tr("Change folder"), detail, false)
        }
        Change::DeleteGroup { group } => {
            let id = folder_at(&tree, &checked(group)?).ok_or(NO_FOLDER)?;
            let detail = format!(
                "{}\n\n{}",
                shown(&tree.label(&id)),
                tr("No connection is deleted: what is in it moves up one level.")
            );
            proposal(tr("Delete folder"), detail, true)
        }
        Change::ClearConnections => {
            let items = vault.connections_list()?;
            let folders = tree.all().len();
            if items.is_empty() && folders == 0 {
                return Err("There are no connections or folders.".into());
            }
            let title = tr_args(
                "Delete ALL: {} and {} folders",
                &[&counted(items.len()), &folders],
            );
            proposal(title, lines(&items), true)
        }
    })
}

fn apply(vault: &mut VaultManager, change: &Change) -> Answer {
    match change {
        Change::SaveConnection { id, group, .. } => {
            let after = edited(vault, change)?;
            if let Some(id) = id {
                if moves_away(&vault.profile_by_id(id)?, &after) {
                    // Before saving: there is never an instant with the new
                    // destination still released.
                    let mut access = vault.agent_access()?;
                    access.servers.retain(|server| server.connection_id != *id);
                    vault.agent_access_save(&access)?;
                }
            }
            let saved = vault.connection_save(after)?;
            if let Some(path) = group {
                let folder = vault.group_at(&checked(path)?)?;
                vault.connections_place(std::slice::from_ref(&saved.id), &folder)?;
            }
            return Ok(json!({ "id": saved.id }));
        }
        Change::MoveConnections { connections, group } => {
            let folder = vault.group_at(&checked(group)?)?;
            vault.connections_place(connections, &folder)?;
        }
        Change::DeleteConnections { connections } => vault.connections_delete(connections)?,
        Change::CreateGroup { group } => {
            vault.group_at(&checked(group)?)?;
        }
        Change::EditGroup { .. } => {
            let (_, group) = altered(&vault.group_tree()?, change)?;
            vault.group_save(group)?;
        }
        Change::DeleteGroup { group } => {
            let id = folder_at(&vault.group_tree()?, &checked(group)?);
            vault.group_delete(&id.ok_or(NO_FOLDER)?)?;
        }
        Change::ClearConnections => vault.connections_clear()?,
    }
    Ok(json!({}))
}

/// The connection as it would be, with the credential it already had.
fn edited(vault: &VaultManager, change: &Change) -> Result<ConnectionProfile, Refusal> {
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
fn altered(tree: &GroupTree, change: &Change) -> Result<(String, Group), Refusal> {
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

fn chosen(vault: &VaultManager, ids: &[String]) -> Result<Vec<ConnectionProfile>, Refusal> {
    if ids.is_empty() || ids.len() > MAX_ITEMS {
        return Err(Refusal(format!("Give from 1 to {MAX_ITEMS} connections.")));
    }
    let find = |id: &String| vault.profile_by_id(id).map_err(|_| NO_CONNECTION.into());
    ids.iter().map(find).collect()
}

/// `None` at the root or if some part does not exist.
fn folder_at(tree: &GroupTree, path: &[String]) -> Option<String> {
    let mut at = None;
    for name in path {
        let parent = at.as_deref().unwrap_or(ROOT);
        at = Some(tree.find(parent, name)?.id.clone());
    }
    at
}

fn checked(path: &[String]) -> Result<Vec<String>, Refusal> {
    if path.len() > MAX_DEPTH {
        return Err("Too many folders, one inside another.".into());
    }
    path.iter().map(|name| clean(name)).collect()
}

fn clean(text: &str) -> Result<String, Refusal> {
    let text = text.trim();
    let sound = !text.is_empty() && text.chars().count() <= MAX_TEXT;
    if !sound || text.chars().any(char::is_control) {
        return Err("There is a text that is empty, too long or has invalid characters.".into());
    }
    Ok(text.to_string())
}

fn moves_away(before: &ConnectionProfile, after: &ConnectionProfile) -> bool {
    (&before.host, before.port, &before.username) != (&after.host, after.port, &after.username)
}

fn has_credential(item: &ConnectionProfile) -> bool {
    item.password.is_some() || item.private_key.is_some() || item.keychain_id.is_some()
}

/// Names can carry characters that fool whoever reads.
fn shown(text: &str) -> String {
    visible_command(text)
}

fn value(text: &str) -> String {
    match text {
        "" => tr("(none)"),
        text => shown(text),
    }
}

fn counted(total: usize) -> String {
    tr_n("{n} connection", "{n} connections", total as i64)
}
