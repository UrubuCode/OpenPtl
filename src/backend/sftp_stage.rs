//! Staging a remote file on this computer so the system can drag it out.
//!
//! A drag out of the window hands the operating system a LOCAL path, and the
//! file lives on a server. The copy is made first, into a folder of its own
//! under the temporary directory, and only up to `STAGE_LIMIT`: a larger file
//! is refused with a sentence instead of freezing a drag the person is holding.
//!
//! The staged copy is plain text on disk, exactly as a download would be, and
//! is owned by `external_edit::scratch`: deleted when a drag is cancelled or
//! fails, after `STAGE_TTL`, on exit, and swept at the next start.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Result};

use super::external_edit::{purge_staged, scratch_root, sweep_staged, Scratch};
use super::Backend;

/// Largest file that is staged for a drag out: 128 MiB.
pub const STAGE_LIMIT: u64 = 128 * 1024 * 1024;
const STAGE_TTL: Duration = Duration::from_secs(30 * 60);

/// What staging refused, so the interface can say it in the person's language.
#[derive(Debug, PartialEq, Eq)]
pub enum StageError {
    Folder,
    TooLarge,
}

impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Folder => write!(f, "folders cannot be staged"),
            Self::TooLarge => write!(f, "file above the staging limit"),
        }
    }
}

impl std::error::Error for StageError {}

/// Whether a size fits. Unknown sizes are refused: a server that will not say
/// how large a file is gets no unbounded copy.
pub fn within_limit(size: Option<u64>) -> bool {
    size.is_some_and(|size| size <= STAGE_LIMIT)
}

impl Backend {
    /// Copies one remote file into a fresh temporary folder and returns its path.
    pub fn sftp_stage(&self, session_id: &str, remote_path: &str) -> Result<PathBuf> {
        super::sftp_ops::refuse_relative(remote_path)?;
        let session = self.sftp_session(session_id)?;
        let remote = remote_path.to_string();
        let (is_dir, size) = self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let meta = sftp.metadata(remote).await?;
            Ok::<_, anyhow::Error>((meta.is_dir(), meta.size))
        })?;
        if is_dir {
            return Err(anyhow!(StageError::Folder));
        }
        if !within_limit(size) {
            return Err(anyhow!(StageError::TooLarge));
        }

        // The folder belongs to the edit scratch area: one owner per copy, deleted
        // on discard, on exit and by the sweep at the next start.
        sweep_staged(STAGE_TTL);
        let folder = scratch_root().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&folder)?;
        match self.sftp_download(session_id, remote_path, &folder) {
            Ok(path) => {
                Scratch::track_staged(path.clone());
                Ok(path)
            }
            Err(error) => {
                let _ = std::fs::remove_dir_all(&folder);
                Err(error)
            }
        }
    }
}

/// Removes one staged copy (its folder) when it will not be used.
pub fn discard(staged: &Path) {
    purge_staged(staged);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_size_within_the_limit_is_staged() {
        assert!(within_limit(Some(0)));
        assert!(within_limit(Some(STAGE_LIMIT)));
        assert!(!within_limit(Some(STAGE_LIMIT + 1)));
        assert!(!within_limit(None));
    }

    #[test]
    fn discard_never_leaves_the_staging_folder() {
        let root = scratch_root().join(format!("test-discard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        std::fs::write(&file, b"x").unwrap();
        Scratch::track_staged(file.clone());
        discard(&file);
        assert!(!root.exists());
        // A path elsewhere is left alone.
        let other = std::env::temp_dir().join("openptl-not-staged.txt");
        std::fs::write(&other, b"x").unwrap();
        discard(&other);
        assert!(other.exists());
        let _ = std::fs::remove_file(other);
    }
}
