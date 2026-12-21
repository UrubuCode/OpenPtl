//! Uploading a file or a whole folder from this computer.
//!
//! A tree is ONE operation with ONE progress, never a hundred queue rows. The
//! local side is read first (`scan`, plain `std::fs`, off the event loop by the
//! caller) so the total is known before a byte travels, and the walk is
//! iterative: a deep tree costs heap, never stack.
//!
//! What the walk refuses, each counted and reported rather than silent:
//! - a symbolic link or junction INSIDE the tree is skipped, never followed:
//!   following one walks off the tree, possibly into the whole disk or into a
//!   loop. Only the item the person dropped is followed;
//! - a name that is not a plain name (control characters, not UTF-8) is skipped;
//! - past `MAX_DEPTH` levels or `MAX_ENTRIES` items the upload is refused as a
//!   whole before anything is created, because half a tree is worse than none.
//!
//! What the transfer tolerates: a file that fails does not stop its siblings.
//! Each file is written under a temporary name and renamed into place, so a
//! connection that dies halfway leaves no half file under the real name. A
//! folder that cannot be created skips everything under it. An existing FOLDER
//! at the destination is merged into only after the person said "replace":
//! same-named files are replaced and nothing else is ever deleted.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::sftp_ops::join_remote;
use super::Backend;

/// Deepest folder level walked. Real trees rarely pass 20.
pub(crate) const MAX_DEPTH: usize = 64;
/// Most items one upload may hold; a bigger one is almost surely a mistake
/// (a drive root, a `node_modules`) and would take the server's channel for hours.
pub(crate) const MAX_ENTRIES: usize = 200_000;
/// A write request that every server accepts.
const CHUNK: usize = 32 * 1024;

/// What a local tree holds.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Folders to create, relative with `/`, parents before children.
    pub dirs: Vec<String>,
    /// Files: local path, relative remote path, size.
    pub files: Vec<(PathBuf, String, u64)>,
    pub links: usize,
    pub unusable: usize,
}

impl Plan {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.2).sum()
    }
}

/// Where an upload stands.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: usize,
    pub total_files: usize,
}

/// How an upload ended. Failures of single files do not make it an `Err`.
#[derive(Debug)]
pub struct Outcome {
    pub target: String,
    pub files: usize,
    pub failed: usize,
    pub first_error: Option<String>,
    pub links: usize,
    pub unusable: usize,
}

/// Whether a file name is a plain name that belongs inside a folder.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && !name.chars().any(|ch| ch.is_control())
}

/// Walks a local folder without following links.
pub(crate) fn scan(root: &Path) -> Result<Plan> {
    let mut plan = Plan::default();
    // (local folder, its relative remote path, depth)
    let mut pending = vec![(root.to_path_buf(), String::new(), 0usize)];

    while let Some((folder, relative, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            // The root unreadable is the whole job failing; a subfolder
            // unreadable is one folder skipped.
            Err(error) if depth == 0 => {
                return Err(error).with_context(|| format!("Could not read {}", folder.display()))
            }
            Err(_) => {
                plan.unusable += 1;
                continue;
            }
        };
        let mut subfolders = Vec::new();
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                plan.unusable += 1;
                continue;
            };
            if !plain_name(&name) {
                plan.unusable += 1;
                continue;
            }
            // `file_type` here does NOT follow a link.
            let Ok(kind) = entry.file_type() else {
                plan.unusable += 1;
                continue;
            };
            let below = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if kind.is_symlink() {
                plan.links += 1;
            } else if kind.is_dir() {
                if depth + 1 > MAX_DEPTH {
                    return Err(anyhow!("The folder is nested too deeply to upload"));
                }
                plan.dirs.push(below.clone());
                subfolders.push((entry.path(), below, depth + 1));
            } else if kind.is_file() {
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                plan.files.push((entry.path(), below, size));
            } else {
                plan.unusable += 1;
            }
            if plan.dirs.len() + plan.files.len() > MAX_ENTRIES {
                return Err(anyhow!("The folder holds too many items to upload at once"));
            }
        }
        // Pushed in reverse so the walk stays in directory order.
        pending.extend(subfolders.into_iter().rev());
    }
    // Parents were pushed before their children by construction, but sorting
    // makes the guarantee independent of the walk order.
    plan.dirs.sort_by_key(|dir| dir.matches('/').count());
    Ok(plan)
}

/// The name a local item keeps on the server.
pub(crate) fn remote_name(local: &Path) -> Result<String> {
    let name = local
        .file_name()
        .and_then(|part| part.to_str())
        .ok_or_else(|| anyhow!("Local path has no file name"))?;
    if !plain_name(name) {
        return Err(anyhow!("That name cannot be used as a destination"));
    }
    super::sftp_drop::drop_name(name)
}

impl Backend {
    /// Whether the name this local item would take is already taken.
    pub fn sftp_upload_conflict(
        &self,
        session_id: &str,
        local: &Path,
        remote_dir: &str,
    ) -> Result<Option<String>> {
        let name = remote_name(local)?;
        let target = join_remote(remote_dir, &name);
        Ok(self.sftp_exists(session_id, &target)?.then_some(name))
    }

    /// Uploads a file, or a folder with everything under it.
    pub fn sftp_upload_tree(
        &self,
        session_id: &str,
        local: &Path,
        remote_dir: &str,
        replace: bool,
        progress: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<Outcome> {
        let name = remote_name(local)?;
        let target = join_remote(remote_dir, &name);
        // `metadata` follows: the item the person dropped is theirs to choose.
        let meta = std::fs::metadata(local)
            .with_context(|| format!("Could not read {}", local.display()))?;
        let is_dir = meta.is_dir();
        let plan = if is_dir {
            scan(local)?
        } else {
            Plan {
                files: vec![(local.to_path_buf(), String::new(), meta.len())],
                ..Plan::default()
            }
        };

        let session = self.sftp_session(session_id)?;
        let root = target.clone();
        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            prepare_root(&sftp, &root, is_dir, replace).await?;

            let total = Progress {
                done_bytes: 0,
                total_bytes: plan.total_bytes(),
                done_files: 0,
                total_files: plan.files.len(),
            };
            let mut state = total;
            progress(state);
            let mut report = Outcome {
                target: root.clone(),
                files: plan.files.len(),
                failed: 0,
                first_error: None,
                links: plan.links,
                unusable: plan.unusable,
            };
            let note = |report: &mut Outcome, error: String| {
                report.failed += 1;
                report.first_error.get_or_insert(error);
            };

            let mut dead: Vec<String> = Vec::new();
            for dir in &plan.dirs {
                if dead.iter().any(|bad| dir.starts_with(&format!("{bad}/"))) {
                    dead.push(dir.clone());
                    continue;
                }
                let remote = join_remote(&root, dir);
                if let Err(error) = make_dir(&sftp, &remote).await {
                    dead.push(dir.clone());
                    note(&mut report, format!("{error:#}"));
                }
            }

            for (path, relative, size) in &plan.files {
                let below = relative.rsplit_once('/').map(|(dir, _)| dir);
                let blocked = below.is_some_and(|dir| {
                    dead.iter()
                        .any(|bad| dir == bad || dir.starts_with(&format!("{bad}/")))
                });
                if blocked {
                    state.done_bytes += size;
                    state.done_files += 1;
                    progress(state);
                    report.failed += 1;
                    continue;
                }
                let remote = if relative.is_empty() {
                    root.clone()
                } else {
                    join_remote(&root, relative)
                };
                let before = state.done_bytes;
                let result = send_file(&sftp, path, &remote, replace, |sent| {
                    let mut now = state;
                    now.done_bytes = before + sent;
                    progress(now);
                })
                .await;
                // A file that failed still counts as passed, or the bar stalls.
                state.done_bytes = before + size;
                state.done_files += 1;
                progress(state);
                if let Err(error) = result {
                    note(&mut report, format!("{error:#}"));
                }
            }
            Ok::<Outcome, anyhow::Error>(report)
        })
    }

    /// Uploads one local file, replacing a file of the same name, with no
    /// progress. Kept for the detached window, which has no queue.
    pub fn sftp_upload(&self, session_id: &str, local: &Path, remote_dir: &str) -> Result<String> {
        let outcome = self.sftp_upload_tree(session_id, local, remote_dir, true, |_| {})?;
        match outcome.first_error {
            Some(error) => Err(anyhow!(error)),
            None => Ok(outcome.target),
        }
    }
}

/// Checks what is at the destination of the root, and makes the folder.
async fn prepare_root(
    sftp: &russh_sftp::client::SftpSession,
    root: &str,
    is_dir: bool,
    replace: bool,
) -> Result<()> {
    let exists = sftp.try_exists(root.to_string()).await.unwrap_or(false);
    if !exists {
        if is_dir {
            sftp.create_dir(root.to_string()).await?;
        }
        return Ok(());
    }
    if !replace {
        return Err(anyhow!("Something with that name already exists"));
    }
    let remote_is_dir = sftp.metadata(root.to_string()).await?.is_dir();
    match (is_dir, remote_is_dir) {
        // Merge: nothing is deleted.
        (true, true) => Ok(()),
        (true, false) => Err(anyhow!("A file with that name already exists")),
        (false, true) => Err(anyhow!("A folder with that name already exists")),
        (false, false) => Ok(()),
    }
}

/// Creates a folder, accepting one that is already there.
async fn make_dir(sftp: &russh_sftp::client::SftpSession, path: &str) -> Result<()> {
    if sftp.try_exists(path.to_string()).await.unwrap_or(false) {
        return if sftp.metadata(path.to_string()).await?.is_dir() {
            Ok(())
        } else {
            Err(anyhow!("A file with that name already exists"))
        };
    }
    sftp.create_dir(path.to_string()).await?;
    Ok(())
}

/// Writes one file under a temporary name and renames it into place.
async fn send_file(
    sftp: &russh_sftp::client::SftpSession,
    local: &Path,
    remote: &str,
    replace: bool,
    sent: impl Fn(u64),
) -> Result<()> {
    let (dir, name) = remote.rsplit_once('/').unwrap_or(("", remote));
    let part = format!("{dir}/.{name}.{}.part", uuid::Uuid::new_v4());

    let written: Result<()> = async {
        let mut source = tokio::fs::File::open(local)
            .await
            .with_context(|| format!("Could not open {}", local.display()))?;
        let mut sink = sftp.create(part.clone()).await?;
        let mut buffer = vec![0u8; CHUNK];
        let mut total = 0u64;
        loop {
            let read = source.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            sink.write_all(&buffer[..read]).await?;
            total += read as u64;
            sent(total);
        }
        // Closing is what flushes: the rename must not run ahead of the last
        // write, and a handle left open is a file some servers do not list.
        sink.shutdown().await?;
        super::sftp_drop::clear_target(sftp, remote, replace).await?;
        sftp.rename(part.clone(), remote.to_string()).await?;
        Ok(())
    }
    .await;

    if written.is_err() {
        let _ = sftp.remove_file(part).await;
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openptl-tree-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_tree_is_listed_with_parents_before_children() {
        let root = scratch("tree");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/deep.txt"), b"12345").unwrap();
        std::fs::write(root.join("top.txt"), b"1").unwrap();

        let plan = scan(&root).unwrap();
        assert_eq!(plan.dirs, vec!["a", "a/b"]);
        assert_eq!(plan.files.len(), 2);
        assert_eq!(plan.total_bytes(), 6);
        assert!(plan.files.iter().any(|file| file.1 == "a/b/deep.txt"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_tree_deeper_than_the_cap_is_refused_whole() {
        let root = scratch("deep");
        let mut path = root.clone();
        for _ in 0..(MAX_DEPTH + 2) {
            path.push("d");
        }
        // Some file systems refuse a path this long; the cap is what is under test.
        if std::fs::create_dir_all(&path).is_ok() {
            assert!(scan(&root).is_err());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_empty_folder_is_still_a_folder() {
        let root = scratch("empty");
        std::fs::create_dir_all(root.join("vazio")).unwrap();
        let plan = scan(&root).unwrap();
        assert_eq!(plan.dirs, vec!["vazio"]);
        assert!(plan.files.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_name_that_could_climb_or_lie_is_not_plain() {
        for bad in ["", ".", "..", "a/b", "a\\b", "line\nbreak", "nul\0"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
        assert!(plain_name("relatório final.txt"));
        assert!(remote_name(Path::new("C:/x/..")).is_err());
        assert_eq!(remote_name(Path::new("C:/x/doc.txt")).unwrap(), "doc.txt");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_tree_is_skipped_not_followed() {
        let root = scratch("link");
        let outside = scratch("outside");
        std::fs::write(outside.join("secret.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
        std::fs::write(root.join("own.txt"), b"y").unwrap();

        let plan = scan(&root).unwrap();
        assert_eq!(plan.links, 1);
        assert_eq!(plan.files.len(), 1);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(outside);
    }
}
