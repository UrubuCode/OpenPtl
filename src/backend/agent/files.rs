//! SFTP for an application, over a connection it already opened.
//!
//! # Typed verbs, and why that is the whole point
//!
//! An application with commands could already move bytes with `cat` and a
//! redirect. Nothing here widens what it reaches on an ordinary account —
//! what it changes is what the PERSON sees: a transfer with a name, a
//! size and a destination, instead of a shell line they have to parse.
//!
//! It is also the only way a smaller ceiling can exist at all. SFTP's
//! verbs are typed and we choose which ones we send, so "may read files
//! and may not change them" is a limit this code can keep. For commands
//! it is not, which is why there is no read-only mode for those.
//!
//! # Writes land with the account's own permissions
//!
//! Nothing here sends a mode on create. The server applies the account's
//! umask, so an uploaded file arrives readable and writable by its owner
//! and **not executable** — the ordinary SFTP behaviour. Making a file
//! executable is `set_permissions`, which has a scope of its own, because
//! on an SFTP-only account that is the whole distance between data and a
//! program.
//!
//! # A write goes to a temporary name
//!
//! Bytes arrive in pieces, bounded by the channel's frame. A write
//! straight to the destination would leave a half file there if the
//! application stopped in the middle — and half a file that looks whole
//! is worse than no file. The pieces go to `<name>.openptl-part` and the
//! rename happens on the last one.

use std::sync::atomic::Ordering;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::connections::Stop;
use super::questions::{AgentAnswer, QuestionKind, ASK_LIMIT};
use super::requests::{describe, Answer, Client, Refusal, NO_CONNECTION};
use super::uploads::Uploads;
use super::AgentLink;
use crate::libs::cancel::CancelToken;
use crate::permissions;

/// Most bytes one message may carry, before base64.
///
/// The channel closes on a line over 64 KiB and base64 costs a third, so
/// this is the raw payload that still fits with room for the envelope. A
/// bigger file is not refused: it arrives in several pieces.
pub(super) const CHUNK: usize = 32 * 1024;

/// Most entries one listing answers with.
///
/// A directory with a hundred thousand files would otherwise build one
/// message nobody can send and nothing can read.
const MAX_ENTRIES: usize = 500;

/// Suffix of a write in progress. Visible on purpose: a transfer that
/// died leaves something whose name says what it is.
const PART: &str = ".openptl-part";

/// Where a write really goes while it is in progress.
pub(super) fn part_of(path: &str) -> String {
    format!("{path}{PART}")
}

pub(super) async fn list(sftp: &SftpSession, path: &str) -> Answer {
    let mut entries: Vec<Value> = Vec::new();
    let mut cut = false;
    for entry in sftp.read_dir(path.to_string()).await.map_err(failed)? {
        if entries.len() >= MAX_ENTRIES {
            cut = true;
            break;
        }
        let meta = entry.metadata();
        entries.push(json!({
            "name": entry.file_name(),
            "kind": kind_of(&entry),
            "size": meta.size.unwrap_or(0),
            "mode": meta.permissions.unwrap_or(0) & 0o7777,
            "modified": meta.mtime.unwrap_or(0),
        }));
    }
    Ok(json!({ "path": path, "entries": entries, "truncated": cut }))
}

pub(super) async fn stat(sftp: &SftpSession, path: &str) -> Answer {
    let meta = sftp.metadata(path.to_string()).await.map_err(failed)?;
    Ok(json!({
        "path": path,
        "kind": if meta.is_dir() { "dir" } else { "file" },
        "size": meta.size.unwrap_or(0),
        "mode": meta.permissions.unwrap_or(0) & 0o7777,
        "modified": meta.mtime.unwrap_or(0),
    }))
}

/// Reads one piece. `offset` past the end answers empty with `eof`.
pub(super) async fn read(sftp: &SftpSession, path: &str, offset: u64) -> Answer {
    let mut file = sftp.open(path.to_string()).await.map_err(failed)?;
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|error| Refusal(format!("Could not seek in {path}: {error}")))?;

    let mut buffer = vec![0u8; CHUNK];
    let mut filled = 0usize;
    // One `read` may answer short without being at the end, so it is
    // called until the buffer fills or the file really ends. Treating a
    // short read as the end truncated files silently.
    while filled < buffer.len() {
        let read = file
            .read(&mut buffer[filled..])
            .await
            .map_err(|error| Refusal(format!("Could not read {path}: {error}")))?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    buffer.truncate(filled);

    Ok(json!({
        "path": path,
        "offset": offset,
        "data": BASE64.encode(&buffer),
        "eof": filled < CHUNK,
    }))
}

/// Writes one piece. The last one renames the part into place.
pub(super) async fn write(
    sftp: &SftpSession,
    uploads: &Uploads,
    path: &str,
    offset: u64,
    data: &str,
    last: bool,
) -> Answer {
    let bytes = BASE64
        .decode(data)
        .map_err(|_| Refusal::from("`data` is not base64."))?;
    if bytes.len() > CHUNK {
        return Err(Refusal(format!(
            "A piece carries at most {CHUNK} bytes; this one carries {}.",
            bytes.len()
        )));
    }
    uploads.advance(path, offset, bytes.len() as u64)?;

    let part = part_of(path);
    // Truncate only at the start. Without this, a second piece would
    // empty what the first one wrote.
    let flags = if offset == 0 {
        OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE
    } else {
        OpenFlags::CREATE | OpenFlags::WRITE
    };
    // No mode: the server applies the account's umask, so the file lands
    // with the ordinary permissions and never executable.
    let mut file = sftp
        .open_with_flags(part.clone(), flags)
        .await
        .map_err(failed)?;
    file.seek(std::io::SeekFrom::Start(offset))
        .await
        .map_err(|error| Refusal(format!("Could not seek in {part}: {error}")))?;
    file.write_all(&bytes)
        .await
        .map_err(|error| Refusal(format!("Could not write {part}: {error}")))?;
    // Closing is what flushes: the rename must not run ahead of the last
    // write, and a handle left open is a file some servers do not list.
    file.shutdown()
        .await
        .map_err(|error| Refusal(format!("Could not close {part}: {error}")))?;

    if !last {
        return Ok(json!({ "path": path, "written": offset + bytes.len() as u64, "done": false }));
    }

    // Some servers refuse a rename onto a name that exists.
    let _ = sftp.remove_file(path.to_string()).await;
    sftp.rename(part, path.to_string()).await.map_err(failed)?;
    uploads.finish(path);
    Ok(json!({ "path": path, "written": offset + bytes.len() as u64, "done": true }))
}

pub(super) async fn mkdir(sftp: &SftpSession, path: &str) -> Answer {
    sftp.create_dir(path.to_string()).await.map_err(failed)?;
    Ok(json!({ "path": path }))
}

pub(super) async fn rename(sftp: &SftpSession, from: &str, to: &str) -> Answer {
    sftp.rename(from.to_string(), to.to_string())
        .await
        .map_err(failed)?;
    Ok(json!({ "path": to }))
}

/// Removes a file, or an **empty** directory.
///
/// There is no recursive delete: it would be a walk OpenPtl performs on
/// the application's word, following whatever the server lists back. An
/// application with commands writes `rm -r` and the person reads it.
pub(super) async fn delete(sftp: &SftpSession, path: &str) -> Answer {
    let meta = sftp.metadata(path.to_string()).await.map_err(failed)?;
    if meta.is_dir() {
        sftp.remove_dir(path.to_string()).await.map_err(failed)?;
    } else {
        sftp.remove_file(path.to_string()).await.map_err(failed)?;
    }
    Ok(json!({ "path": path }))
}

pub(super) async fn chmod(sftp: &SftpSession, path: &str, mode: u32) -> Answer {
    let mut attrs = sftp.metadata(path.to_string()).await.map_err(failed)?;
    attrs.permissions = Some(mode & 0o7777);
    attrs.size = None;
    sftp.set_metadata(path.to_string(), attrs)
        .await
        .map_err(failed)?;
    Ok(json!({ "path": path, "mode": mode & 0o7777 }))
}

fn kind_of(entry: &russh_sftp::client::fs::DirEntry) -> &'static str {
    let meta = entry.metadata();
    if meta.is_dir() {
        "dir"
    } else if meta.is_symlink() {
        "link"
    } else {
        "file"
    }
}

/// The server's refusal, passed on as its own.
///
/// Never dressed up as one of ours: "permission denied" from the server
/// and "you lack the scope" are different problems, and only one of them
/// is solved by asking the person for a permission.
fn failed(error: russh_sftp::client::error::Error) -> Refusal {
    Refusal(format!("The server refused: {error}"))
}

/// What to do with the files. The tag is `action`.
///
/// Each one names the scope it needs, in `FileAction::scope`, so a verb
/// added later cannot reach the server without having said what it costs.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum FileAction {
    List {
        path: String,
    },
    Stat {
        path: String,
    },
    Read {
        path: String,
        #[serde(default)]
        offset: u64,
    },
    Write {
        path: String,
        #[serde(default)]
        offset: u64,
        data: String,
        #[serde(default)]
        last: bool,
    },
    Mkdir {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    Delete {
        path: String,
    },
    Chmod {
        path: String,
        mode: u32,
    },
}

impl FileAction {
    /// The ceiling each verb needs.
    ///
    /// Listing is apart from reading because the names of files are a
    /// smaller thing to hand over than their contents, and SFTP's verbs
    /// are typed enough for that line to be kept. `chmod` is apart from
    /// writing because on an SFTP-only account it is the whole distance
    /// between data and a program.
    fn scope(&self) -> &'static str {
        match self {
            FileAction::List { .. } => permissions::SFTP_LIST,
            FileAction::Stat { .. } | FileAction::Read { .. } => permissions::SFTP_READ,
            FileAction::Write { .. }
            | FileAction::Mkdir { .. }
            | FileAction::Rename { .. }
            | FileAction::Delete { .. } => permissions::SFTP_WRITE,
            FileAction::Chmod { .. } => permissions::SFTP_CHMOD,
        }
    }

    /// What the person reads in the window, when it is asked.
    fn described(&self) -> String {
        match self {
            FileAction::List { path } => format!("List {path}"),
            FileAction::Stat { path } => format!("Look at {path}"),
            FileAction::Read { path, .. } => format!("Download {path}"),
            FileAction::Write { path, .. } => format!("Upload to {path}"),
            FileAction::Mkdir { path } => format!("Create the folder {path}"),
            FileAction::Rename { from, to } => format!("Rename {from} to {to}"),
            FileAction::Delete { path } => format!("Delete {path}"),
            FileAction::Chmod { path, mode } => {
                format!("Set the permissions of {path} to {mode:o}")
            }
        }
    }
}

impl AgentLink {
    /// SFTP on a connection this application already opened.
    ///
    /// Three checks before a byte moves, in this order: the connection is
    /// one of ITS connections, the grant reaches the verb ON THAT
    /// connection, and the person says yes when the release asks every
    /// time. The order matters -- a scope checked before ownership would
    /// let an application learn which connection ids exist.
    pub(super) async fn files(
        &self,
        client: &Client,
        connection: &str,
        action: FileAction,
        call: CancelToken,
    ) -> Answer {
        let found = self
            .connections
            .get(connection, client.id)
            .ok_or(NO_CONNECTION)?;
        self.require(client, &[action.scope()], call.clone())
            .await?;
        self.still_released(client, &found.profile, found.mode, action.scope())?;

        let scope = action.scope();
        let app = self.app_of(&client.key);
        let may = app
            .as_ref()
            .map(|app| app.may(&found.profile.id, scope))
            .unwrap_or(false);
        if !may {
            // The refusal names the scope, because that is what the
            // application has to put in `request_access` to ask for it.
            return Err(Refusal(format!(
                "This application may not do that on this connection. Missing permission: \
                 {scope}. Ask for it with request_access."
            )));
        }

        // Files follow the server's release, exactly like a command. A
        // question on every one of them would push the application to
        // `cat` and a redirect instead, where the person sees less.
        if !found.is_free() {
            let (_, signal) = self.grant_of(client)?;
            let stop = Stop {
                call,
                access: self.cut_signal(),
                vault: signal,
            };
            let kind = QuestionKind::Command(action.described());
            let answer = self
                .questions
                .ask(
                    kind,
                    &describe(&found.profile),
                    &client.agent,
                    &client.key,
                    ASK_LIMIT,
                    &stop,
                )
                .await?;
            if answer == AgentAnswer::AllowAll {
                found.free.store(true, Ordering::Relaxed);
            }
        }

        // One at a time on a connection, as commands are: two transfers
        // interleaved on one channel is a corrupt file on each.
        let _busy = found.busy.lock().await;
        let sftp = found
            .session
            .open_sftp()
            .await
            .map_err(|error| Refusal(format!("Could not open SFTP: {error}")))?;

        match action {
            FileAction::List { path } => list(&sftp, &path).await,
            FileAction::Stat { path } => stat(&sftp, &path).await,
            FileAction::Read { path, offset } => read(&sftp, &path, offset).await,
            FileAction::Write {
                path,
                offset,
                data,
                last,
            } => write(&sftp, &found.uploads, &path, offset, &data, last).await,
            FileAction::Mkdir { path } => mkdir(&sftp, &path).await,
            FileAction::Rename { from, to } => rename(&sftp, &from, &to).await,
            FileAction::Delete { path } => delete(&sftp, &path).await,
            FileAction::Chmod { path, mode } => chmod(&sftp, &path, mode).await,
        }
    }
}
