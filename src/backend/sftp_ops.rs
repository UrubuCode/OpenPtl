//! Transfer and maintenance of remote files, over the open session.
//!
//! Separate from `sftp.rs` because listing is reading and this writes:
//! deleting and overwriting deserve to sit where the two are seen together.
//!
//! Everything goes through `tokio::io::copy`, never by reading the whole file
//! into memory: a `.tar` of a few gigabytes would take the application down,
//! and the vault it protects goes down with it.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use tokio::io::copy;

use super::Backend;

impl Backend {
    /// Downloads a remote file to a local folder, returning the destination.
    ///
    /// The name comes from the remote path, but is used only as a name: a
    /// hostile server answering `../../.ssh/authorized_keys` would write
    /// outside the chosen folder.
    pub fn sftp_download(
        &self,
        session_id: &str,
        remote_path: &str,
        into: &Path,
    ) -> Result<PathBuf> {
        let name = safe_name(remote_path)?;
        let target = into.join(&name);

        // Belt and braces: if after joining, the destination is no longer
        // inside the chosen folder, the name went through `safe_name` and
        // still moved somewhere else.
        if target.parent() != Some(into) {
            return Err(anyhow!("Remote file name that cannot be saved here"));
        }

        let session = self.sftp_session(session_id)?;
        let remote = remote_path.to_string();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let mut source = sftp.open(remote).await?;
            let mut file = tokio::fs::File::create(&destination)
                .await
                .with_context(|| format!("Could not create {}", destination.display()))?;
            copy(&mut source, &mut file).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Uploads a local file to the open remote directory.
    pub fn sftp_upload(&self, session_id: &str, local: &Path, remote_dir: &str) -> Result<String> {
        let name = local
            .file_name()
            .and_then(|part| part.to_str())
            .ok_or_else(|| anyhow!("Local path has no file name"))?
            .to_string();
        let target = join_remote(remote_dir, &name);
        let session = self.sftp_session(session_id)?;
        let source = local.to_path_buf();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let mut file = tokio::fs::File::open(&source)
                .await
                .with_context(|| format!("Could not open {}", source.display()))?;
            let mut remote = sftp.create(destination).await?;
            copy(&mut file, &mut remote).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Creates a folder inside the open remote directory.
    pub fn sftp_mkdir(&self, session_id: &str, remote_dir: &str, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(anyhow!("Invalid folder name"));
        }

        let target = join_remote(remote_dir, name);
        let session = self.sftp_session(session_id)?;
        let path = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            sftp.create_dir(path).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Renames or moves: in SFTP it is the same operation.
    ///
    /// A name without a slash is a rename inside the current folder; a path
    /// with a slash is a move. What the user typed decides, rather than two
    /// different commands in the interface for the same call.
    pub fn sftp_rename(&self, session_id: &str, from: &str, to: &str) -> Result<String> {
        refuse_relative(from)?;
        let to = to.trim();
        if to.is_empty() || to == "." || to == ".." {
            return Err(anyhow!("Invalid destination name"));
        }

        let target = if to.contains('/') {
            to.to_string()
        } else {
            join_remote(&Backend::sftp_parent(from), to)
        };

        if target == from {
            return Ok(target);
        }

        let session = self.sftp_session(session_id)?;
        let origin = from.to_string();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // SFTP v3's RENAME fails if the destination exists, and that is what
            // we want: overwriting by mistake while renaming cannot be undone.
            if sftp.try_exists(destination.clone()).await.unwrap_or(false) {
                return Err(anyhow!("Something with that name already exists"));
            }

            sftp.rename(origin, destination).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Changes the permissions of a file or folder.
    pub fn sftp_chmod(&self, session_id: &str, path: &str, mode: u32) -> Result<()> {
        refuse_relative(path)?;
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();
        let bits = mode & 0o7777;

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // Only the permissions go in the request. Sending the whole
            // structure would rewrite owner, group and dates with whatever it
            // holds.
            let attrs = russh_sftp::protocol::FileAttributes {
                permissions: Some(bits),
                ..Default::default()
            };
            sftp.set_metadata(target, attrs).await?;
            Ok::<(), anyhow::Error>(())
        })
    }

    /// Deletes a file or an empty folder.
    ///
    /// A folder only if it is empty, on purpose: deleting recursively by
    /// mistake on `/` cannot be undone, and it is the server that says no.
    pub fn sftp_remove(&self, session_id: &str, path: &str, is_dir: bool) -> Result<()> {
        refuse_relative(path)?;
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            if is_dir {
                sftp.remove_dir(target).await?;
            } else {
                sftp.remove_file(target).await?;
            }
            Ok::<(), anyhow::Error>(())
        })
    }
}

/// The last segment of a remote path, refused if it is not a name.
///
/// The server chooses this name, and the destination is a folder of the
/// user's. Refusing only `..` is not enough on Windows: `Path::join` with
/// `C:mau.dll` discards the whole base and writes to the current directory
/// of that drive, `nome.txt:x` opens an alternate stream, and `NUL` accepts
/// the bytes and throws them away — the download would say "done" without
/// having written anything.
fn safe_name(remote_path: &str) -> Result<String> {
    let name = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();

    let refused = name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        || is_reserved(name);

    if refused {
        return Err(anyhow!("Remote file name that cannot be saved here"));
    }

    Ok(name.to_string())
}

/// Names Windows reserves, with or without an extension.
fn is_reserved(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let stem = name.split('.').next().unwrap_or(name);
    RESERVED.iter().any(|bad| stem.eq_ignore_ascii_case(bad))
}

/// Refuses a path that does not point to a real item.
///
/// `.` and `..` arrive from the listing itself, and the server resolves them
/// against the initial directory, not against the folder shown: a `chmod` on
/// `..` would land on the home's parent, which for someone logging in as
/// root is `/`. The interface already avoids offering this, but the refusal
/// lives here because this is where the damage would be done.
pub(super) fn refuse_relative(path: &str) -> Result<()> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(anyhow!("That path does not point to a file or folder"));
    }
    Ok(())
}
/// Joins directory and name without duplicating the slash.
pub(super) fn join_remote(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{}{}", dir, name)
    } else {
        format!("{}/{}", dir, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names the server may send that would escape the chosen folder.
    #[test]
    fn a_hostile_remote_name_never_leaves_the_chosen_folder() {
        // `Path::join` discards the whole base in front of a drive prefix.
        assert!(safe_name("/tmp/C:mau.dll").is_err());
        // Alternate data stream: writes hidden inside another name.
        assert!(safe_name("/tmp/notas.txt:oculto").is_err());
        // Accepts the bytes and throws them away: the download would say "done"
        // for nothing.
        assert!(safe_name("/tmp/NUL").is_err());
        assert!(safe_name("/tmp/nul.txt").is_err());
        assert!(safe_name("/tmp/COM1").is_err());
        // Windows silently trims a trailing dot and space.
        assert!(safe_name("/tmp/arquivo.").is_err());
        assert!(safe_name("/tmp/arquivo ").is_err());
        // Control character in the middle of the name.
    }

    #[test]
    fn a_name_that_is_not_a_name_is_refused() {
        assert!(safe_name("/").is_err());
        assert!(safe_name("..").is_err());
        assert!(safe_name(".").is_err());
        assert!(safe_name("").is_err());
        assert!(safe_name("c:\\\\win").is_err());
    }

    #[test]
    fn only_the_last_segment_becomes_the_local_name() {
        assert_eq!(safe_name("/var/log/syslog").unwrap(), "syslog");
        assert_eq!(safe_name("../../etc/shadow").unwrap(), "shadow");
    }

    #[test]
    fn joining_never_doubles_the_slash() {
        assert_eq!(join_remote("/home/dani", "a.txt"), "/home/dani/a.txt");
        assert_eq!(join_remote("/", "a.txt"), "/a.txt");
    }
}
