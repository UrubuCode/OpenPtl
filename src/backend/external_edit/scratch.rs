//! The local copies an external editor works on.
//!
//! A remote file in plaintext on this disk is exactly what the rest of the
//! product avoids: a remote config can hold credentials. So every copy has an
//! owner that deletes it, and what survives a crash is swept at the next start.
//!
//! One thing outranks tidiness: edits that never reached the server. A copy
//! whose last save was not uploaded is the only copy of that work, so it is
//! kept and the caller is told.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The folder every copy lives in, inside the system temporary directory.
pub(crate) fn root() -> PathBuf {
    std::env::temp_dir().join("openptl-edit")
}

/// A copy older than this at startup belongs to a run that is gone. Younger ones
/// are left alone: another instance of the application may still be watching them.
const STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// Copies still being watched by this process.
static LIVE: Mutex<Vec<Arc<Scratch>>> = Mutex::new(Vec::new());

/// One downloaded file and the folder it sits in.
pub struct Scratch {
    dir: PathBuf,
    file: PathBuf,
    /// A copy staged for a drag out of the window: nobody edits it, so it is
    /// deleted whatever its modification time says.
    staged: bool,
    born: SystemTime,
    /// Modification time of the file when it last matched the server.
    synced: Mutex<Option<SystemTime>>,
}

impl Scratch {
    /// Registers a copy that was just written, which matches the server.
    pub fn track(file: PathBuf) -> Option<Arc<Self>> {
        let dir = file.parent()?.to_path_buf();
        let scratch = Arc::new(Self {
            synced: Mutex::new(modified_at(&file)),
            staged: false,
            born: SystemTime::now(),
            dir,
            file,
        });
        LIVE.lock().ok()?.push(Arc::clone(&scratch));
        Some(scratch)
    }

    /// Registers a copy staged for a drag. It is deleted by `purge`, when its
    /// time runs out, on exit and at the next start.
    pub fn track_staged(file: PathBuf) -> Option<Arc<Self>> {
        let dir = file.parent()?.to_path_buf();
        let scratch = Arc::new(Self {
            synced: Mutex::new(None),
            staged: true,
            born: SystemTime::now(),
            dir,
            file,
        });
        LIVE.lock().ok()?.push(Arc::clone(&scratch));
        Some(scratch)
    }

    pub fn path(&self) -> &Path {
        &self.file
    }

    /// The file as it is now is what the server holds.
    pub fn mark_synced(&self, at: SystemTime) {
        if let Ok(mut synced) = self.synced.lock() {
            *synced = Some(at);
        }
    }

    /// Deletes the copy and stops tracking it. Returns false when it was kept
    /// because it holds edits the server never received.
    pub fn finish(&self) -> bool {
        if let Ok(mut live) = LIVE.lock() {
            live.retain(|other| !std::ptr::eq(Arc::as_ptr(other), self));
        }

        let unsent = !self.staged
            && match (
                modified_at(&self.file),
                self.synced.lock().ok().and_then(|s| *s),
            ) {
                (Some(now), Some(synced)) => now != synced,
                _ => false,
            };
        if unsent {
            return false;
        }
        let _ = std::fs::remove_dir_all(&self.dir);
        true
    }
}

/// On exit: every copy this process still watches is deleted, except the ones
/// holding edits that were never sent.
pub fn finish_all() {
    let all: Vec<Arc<Scratch>> = LIVE
        .lock()
        .map(|mut live| std::mem::take(&mut *live))
        .unwrap_or_default();
    for scratch in all {
        scratch.finish();
    }
}

/// Deletes one staged copy by its path, tracked or not. Anything outside the
/// scratch root is left alone.
pub fn purge_staged(file: &Path) {
    if let Ok(mut live) = LIVE.lock() {
        live.retain(|other| !(other.staged && other.file == file));
    }
    if let Some(folder) = file.parent() {
        if folder.parent() == Some(root().as_path()) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// Deletes the staged copies older than `age`, for a session that stays open
/// longer than the startup sweep would ever reach.
pub fn sweep_staged(age: Duration) {
    let old: Vec<Arc<Scratch>> = LIVE
        .lock()
        .map(|mut live| {
            let (old, kept) = std::mem::take(&mut *live).into_iter().partition(|scratch| {
                scratch.staged && scratch.born.elapsed().is_ok_and(|elapsed| elapsed >= age)
            });
            *live = kept;
            old
        })
        .unwrap_or_default();
    for scratch in old {
        let _ = std::fs::remove_dir_all(&scratch.dir);
    }
}

/// On start: removes what a previous run left behind (a crash, a kill).
pub fn sweep_stale() {
    sweep_older_than(&root(), STALE_AFTER);
}

fn sweep_older_than(root: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let old = newest_change(&path)
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|elapsed| elapsed >= age);
        if old {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// The latest modification time of the folder or anything directly in it.
fn newest_change(dir: &Path) -> Option<SystemTime> {
    let mut newest = modified_at(dir)?;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if let Some(at) = modified_at(&entry.path()) {
            newest = newest.max(at);
        }
    }
    Some(newest)
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_in(label: &str) -> PathBuf {
        scratch_under(&std::env::temp_dir().join("openptl-edit-test"), label)
    }

    fn scratch_under(root: &Path, label: &str) -> PathBuf {
        let dir = root.join(format!("{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secret.conf");
        std::fs::write(&file, "password=hunter2").unwrap();
        file
    }

    #[test]
    fn finishing_removes_the_plaintext_copy() {
        let file = scratch_in("done");
        let scratch = Scratch::track(file.clone()).unwrap();
        assert!(scratch.finish());
        assert!(!file.exists());
        assert!(!file.parent().unwrap().exists());
    }

    /// Edits the server never received are the only copy of that work.
    #[test]
    fn a_copy_with_unsent_edits_is_kept() {
        let file = scratch_in("unsent");
        let scratch = Scratch::track(file.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&file, "edited").unwrap();
        assert!(!scratch.finish());
        assert!(file.exists());

        // Once the upload is confirmed it can go.
        let again = Scratch::track(file.clone()).unwrap();
        again.mark_synced(modified_at(&file).unwrap());
        assert!(again.finish());
        assert!(!file.exists());
    }

    #[test]
    fn the_startup_sweep_removes_old_folders_and_spares_new_ones() {
        // Its own root: the sweep deletes everything under it, and the other tests
        // run at the same time.
        let root = std::env::temp_dir().join(format!("openptl-sweep-{}", uuid::Uuid::new_v4()));
        let old = scratch_under(&root, "old");
        let fresh = scratch_under(&root, "fresh");

        // With a zero age everything is "old"; with a long one, nothing.
        sweep_older_than(&root, Duration::from_secs(3600));
        assert!(old.exists() && fresh.exists());
        sweep_older_than(&root, Duration::ZERO);
        assert!(!old.exists() && !fresh.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod staged_tests {
    use super::*;

    fn staged_file() -> PathBuf {
        let dir = root().join(format!("staged-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("remote.conf");
        std::fs::write(&file, "token=abc").unwrap();
        file
    }

    #[test]
    fn a_staged_copy_is_purged_even_if_its_time_changed() {
        let file = staged_file();
        let owner = Scratch::track_staged(file.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&file, "touched").unwrap();
        assert!(owner.finish(), "nobody edits a staged copy: it always goes");
        assert!(!file.exists());
    }

    #[test]
    fn purging_by_path_removes_the_folder_and_the_owner() {
        let file = staged_file();
        let folder = file.parent().unwrap().to_path_buf();
        Scratch::track_staged(file.clone()).unwrap();
        purge_staged(&file);
        assert!(!folder.exists());
    }

    #[test]
    fn the_staged_sweep_only_takes_old_staged_copies() {
        let young = staged_file();
        Scratch::track_staged(young.clone()).unwrap();

        // Born two hours ago: built by hand so the test never sweeps copies
        // the tests running beside it have just made.
        let old = staged_file();
        let ancient = Arc::new(Scratch {
            dir: old.parent().unwrap().to_path_buf(),
            file: old.clone(),
            staged: true,
            born: SystemTime::now() - Duration::from_secs(7200),
            synced: Mutex::new(None),
        });
        LIVE.lock().unwrap().push(ancient);

        sweep_staged(Duration::from_secs(3600));
        assert!(young.exists(), "a young copy stays");
        assert!(!old.exists(), "an old one goes");
        purge_staged(&young);
    }
}
