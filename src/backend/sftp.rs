//! Remote browsing over SFTP, on an already open session.
//!
//! A new channel on the SAME connection as the shell: a file panel costs
//! neither another handshake nor another authentication.

use anyhow::{anyhow, Result};

use super::sessions::SessionState;
use super::Backend;
use crate::libs::ssh::SshSession;

/// An entry of the remote directory, as the interface needs it.
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at: String,
    /// Permission bits, only the low 12: the rest says the entry's type.
    pub mode: u32,
}

impl Backend {
    /// The live SSH session for an id, ready to open an SFTP channel.
    ///
    /// Shared between listing and transferring: each operation doing its own
    /// lookup would make the states diverge the day one of them changes.
    pub(crate) fn sftp_session(&self, session_id: &str) -> Result<std::sync::Arc<SshSession>> {
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("Session state became inconsistent"))?;
        let open = sessions
            .get(session_id)
            .ok_or_else(|| anyhow!("Session is not open"))?;
        match &open.state {
            SessionState::Open(live) => Ok(std::sync::Arc::clone(&live.session)),
            SessionState::Browsing(session) => Ok(std::sync::Arc::clone(session)),
            SessionState::Connecting => Err(anyhow!("The connection is still opening")),
            SessionState::AwaitingHost(_) => Err(anyhow!("Confirm the host key before browsing")),
            SessionState::Failed(reason) => Err(anyhow!("{}", reason)),
        }
    }
}

impl Backend {
    /// Lists a remote directory through the open session.
    ///
    /// Uses the SAME connection as the shell: a new channel, not a new
    /// connection. Without that each file panel would cost another handshake
    /// and another authentication.
    pub fn sftp_list(&self, session_id: &str, path: &str) -> Result<(String, Vec<RemoteEntry>)> {
        let session = self.sftp_session(session_id)?;

        let requested = if path.trim().is_empty() {
            // First listing: where the person said it should start.
            match session.start_directory() {
                "" => ".".to_string(),
                start => start.to_string(),
            }
        } else {
            path.to_string()
        };

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            // The canonical path comes from the server and is not deduced from
            // the entries: in an empty folder there is no entry to deduce it
            // from, and the bar showed "." while going up led to the root
            // instead of the real parent.
            let canonical = sftp.canonicalize(&requested).await?.to_string();

            // The date layout belongs to the language, not to the code.
            let pattern = crate::lang::tr("%Y-%m-%d %H:%M");
            let mut out = Vec::new();
            for entry in sftp.read_dir(&canonical).await? {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }

                let joined = if canonical.ends_with('/') {
                    format!("{}{}", canonical, name)
                } else {
                    format!("{}/{}", canonical, name)
                };

                out.push(RemoteEntry {
                    name,
                    path: joined,
                    is_dir: entry.file_type().is_dir(),
                    size: entry.metadata().size.unwrap_or(0),
                    mode: entry.metadata().permissions.unwrap_or(0) & 0o7777,
                    modified_at: entry
                        .metadata()
                        .modified()
                        .ok()
                        .and_then(|time| {
                            time.duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|elapsed| elapsed.as_secs() as i64)
                        })
                        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
                        // Local time: the server sends UTC, and the user reads
                        // the date in their own timezone. In Brazil that was a
                        // three-hour difference on every row of the table.
                        .map(|moment| {
                            format_moment(&moment.with_timezone(&chrono::Local), &pattern)
                        })
                        .unwrap_or_default(),
                });
            }

            // Folders before files; within each group, alphabetical order that
            // ignores case: by bytes, `Zebra` came before `abacate`.
            out.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.name.cmp(&b.name))
            });
            Ok((canonical, out))
        })
    }

    /// The parent directory of a remote path.
    pub fn sftp_parent(path: &str) -> String {
        match path.trim_end_matches('/').rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(cut) => path[..cut].to_string(),
        }
    }
}

/// Renders a moment with a layout taken from the catalogue.
///
/// A translator can write an invalid specifier, and chrono panics when asked
/// to display one, so the layout is tried into a buffer first and the
/// English one is the fallback.
fn format_moment(moment: &chrono::DateTime<chrono::Local>, pattern: &str) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    if write!(text, "{}", moment.format(pattern)).is_ok() {
        return text;
    }
    moment.format("%Y-%m-%d %H:%M").to_string()
}
