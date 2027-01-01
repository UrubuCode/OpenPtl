//! Single-instance lock per data directory.
//!
//! Two OpenPtl processes on the same machine used to read, modify and rewrite
//! `mutations.bin` with no lock at all. Writing became atomic, which prevents a
//! half-written file, but does not prevent the classic lost update: both
//! read the same journal, each applies its own mutation, and the second to write
//! erases the first one's batch. The lost batch never goes up to Drive.
//!
//! The lock is the file itself: creating it with `create_new` fails if it already exists, which
//! is atomic in the file system. A file left behind by a
//! crash is adopted if the process that wrote it no longer exists.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

const LOCK_FILE_NAME: &str = "openptl.lock";

/// A live lock. Releases the file when dropped.
#[derive(Debug)]
pub struct InstanceLock {
    path: PathBuf,
}

impl InstanceLock {
    /// Takes the lock of the data directory.
    ///
    /// Returns an error if another live process already holds it.
    pub fn acquire(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)
            .with_context(|| format!("Failed to create directory {}", data_dir.display()))?;
        let path = data_dir.join(LOCK_FILE_NAME);

        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = write!(file, "{}", lock_contents());
                Ok(Self { path })
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Self::adopt_if_stale(&path)
            }
            Err(error) => {
                Err(error).with_context(|| format!("Failed to create lock {}", path.display()))
            }
        }
    }

    /// Adopts a lock whose owner no longer exists.
    ///
    /// Without this, an application crash would leave the vault inaccessible until the
    /// user deleted the file by hand — which is worse than the problem the lock
    /// solves.
    fn adopt_if_stale(path: &Path) -> Result<Self> {
        // Format `<pid> <executable>`. The name matters as much as the number:
        // without it, a PID reused by another program would lock the vault
        // forever.
        let stored = fs::read_to_string(path).unwrap_or_default();
        let mut parts = stored.split_whitespace();
        let owner = parts.next().and_then(|value| value.parse::<u32>().ok());
        let owner_name = parts.next().unwrap_or("").to_string();

        match owner {
            Some(pid) if !owner_name.is_empty() && process_is_alive(pid, &owner_name) => Err(
                anyhow!("OpenPtl is already open on this computer (process {})", pid),
            ),
            _ => {
                // Dead owner, reused PID or old-format file:
                // rewrite it with ours. It is not delete and recreate, so as not to open a
                // window between the two operations.
                fs::write(path, lock_contents())
                    .with_context(|| format!("Failed to adopt lock {}", path.display()))?;
                Ok(Self {
                    path: path.to_path_buf(),
                })
            }
        }
    }
}

/// What goes inside the lock.
fn lock_contents() -> String {
    format!("{} {}", std::process::id(), own_process_name())
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Is the process that wrote the lock still alive?
///
/// Checks PID **and** executable name. The PID alone is not enough: the system reuses
/// numbers, and any program that inherits the previous instance's PID
/// would lock the vault forever — that is exactly what happened in the first
/// version of this.
///
/// When in doubt we answer "alive": a false positive only refuses to open, a false
/// negative would leave two instances touching the same journal.
#[cfg(target_os = "windows")]
fn process_is_alive(pid: u32, name: &str) -> bool {
    // The tasklist CSV output is `"name.exe","pid",...`, so comparing both
    // quoted fields avoids matching a number loose inside another.
    let expected = format!("\"{name}\",\"{pid}\"");
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains(&expected))
        .unwrap_or(true)
}

/// Android runs one process per application and its data directory is private
/// to it: a lock found at startup was always left by a process that is gone.
/// Asking `/proc` or `ps` there answers nothing about others, and "in doubt,
/// alive" would lock the person out of their own vault for good.
#[cfg(target_os = "android")]
fn process_is_alive(_: u32, _: &str) -> bool {
    false
}

#[cfg(not(any(target_os = "windows", target_os = "android")))]
fn process_is_alive(pid: u32, name: &str) -> bool {
    // `comm` is the executable name, truncated to 15 bytes on Linux; comparing
    // by prefix covers that without needing another source.
    if let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) {
        let comm = comm.trim();
        return name.starts_with(comm) || comm.starts_with(name);
    }

    std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .map(|out| {
            let comm = String::from_utf8_lossy(&out.stdout);
            let comm = comm.trim();
            !comm.is_empty() && (name.starts_with(comm) || comm.starts_with(name))
        })
        .unwrap_or(true)
}

/// Name of this process's executable, to write into the lock.
fn own_process_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "openptl".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_second_instance_is_refused() {
        let temp = tempdir().expect("temp");
        let _first = InstanceLock::acquire(temp.path()).expect("first instance");
        assert!(
            InstanceLock::acquire(temp.path()).is_err(),
            "the second instance must be refused"
        );
    }

    #[test]
    fn the_lock_is_released_on_drop() {
        let temp = tempdir().expect("temp");
        {
            let _lock = InstanceLock::acquire(temp.path()).expect("lock");
        }
        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "releasing the lock must free the next opening"
        );
    }

    /// A PID REUSED by another program must not lock the vault.
    ///
    /// The first version stored only the number, and the system reuses PIDs: after
    /// a crash, any program that inherited that number left the
    /// application unable to open, forever. It really happened in manual testing.
    #[test]
    fn a_reused_pid_from_another_program_does_not_lock_us_out() {
        let temp = tempdir().expect("temp");

        // PID of this very test process -- certain to exist -- but with
        // the name of another executable.
        let foreign = format!("{} foreign-program.exe", std::process::id());
        fs::write(temp.path().join(LOCK_FILE_NAME), foreign).expect("write");

        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "a live PID of ANOTHER program must not be treated as our instance"
        );
    }

    /// An old-format lock, with only the number, is also adopted.
    #[test]
    fn a_lock_without_a_name_is_adopted() {
        let temp = tempdir().expect("temp");
        fs::write(
            temp.path().join(LOCK_FILE_NAME),
            std::process::id().to_string(),
        )
        .expect("write");
        assert!(InstanceLock::acquire(temp.path()).is_ok());
    }

    /// A lock left behind by a crash must not lock the vault forever.
    #[test]
    fn a_stale_lock_is_adopted() {
        let temp = tempdir().expect("temp");
        // Improbable PID. 0 will not do: on Windows it is the System Idle Process,
        // which really exists.
        fs::write(temp.path().join(LOCK_FILE_NAME), "4294967294").expect("write");

        assert!(
            InstanceLock::acquire(temp.path()).is_ok(),
            "an orphan lock must be adopted"
        );
    }
}
