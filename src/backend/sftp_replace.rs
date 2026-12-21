//! Putting a file where another may already be, without ever losing both.
//!
//! The first version removed the destination and then renamed. A rename across
//! filesystems fails, and so does a connection that drops between the two steps:
//! the person had clicked Replace and was left with neither file. Here the
//! original is only moved aside, under a hidden name, and moved back if the new
//! one does not make it into place. It is deleted only after that.

use anyhow::{anyhow, Result};

/// The few filesystem calls the replacement needs, so a failing rename can be
/// rehearsed in a test without a server.
pub(super) trait RemoteFs {
    async fn exists(&self, path: &str) -> bool;
    async fn is_dir(&self, path: &str) -> Result<bool>;
    async fn rename(&self, from: &str, to: &str) -> Result<()>;
    async fn remove(&self, path: &str) -> Result<()>;
}

impl RemoteFs for russh_sftp::client::SftpSession {
    async fn exists(&self, path: &str) -> bool {
        self.try_exists(path.to_string()).await.unwrap_or(false)
    }

    async fn is_dir(&self, path: &str) -> Result<bool> {
        Ok(self.metadata(path.to_string()).await?.is_dir())
    }

    async fn rename(&self, from: &str, to: &str) -> Result<()> {
        Ok(self.rename(from.to_string(), to.to_string()).await?)
    }

    async fn remove(&self, path: &str) -> Result<()> {
        Ok(self.remove_file(path.to_string()).await?)
    }
}

/// Refuses early, before any byte moves, if `target` cannot be written.
///
/// Without `replace`, anything there is a refusal. With it, only a FILE can be
/// replaced: replacing a folder would delete a tree, and that is never what a
/// drop is asked to do. Nothing is changed.
pub(super) async fn check_target(fs: &impl RemoteFs, target: &str, replace: bool) -> Result<()> {
    if !fs.exists(target).await {
        return Ok(());
    }
    if !replace {
        return Err(anyhow!("Something with that name already exists"));
    }
    if fs.is_dir(target).await? {
        return Err(anyhow!("A folder with that name already exists"));
    }
    Ok(())
}

/// Moves `from` to `target`. Whatever was at `target` survives any failure.
///
/// The original goes to a hidden backup name first, `from` is renamed into
/// place, and only then is the backup deleted. If the rename fails, the backup
/// goes back and `from` stays where it was, so the caller can still clean it up.
pub(super) async fn install(
    fs: &impl RemoteFs,
    from: &str,
    target: &str,
    replace: bool,
) -> Result<()> {
    check_target(fs, target, replace).await?;
    if !fs.exists(target).await {
        return fs.rename(from, target).await;
    }

    let backup = backup_name(target);
    fs.rename(target, &backup).await?;
    match fs.rename(from, target).await {
        Ok(()) => {
            // The new file is in place; a backup that cannot be removed is
            // only litter and must not turn a success into an error.
            let _ = fs.remove(&backup).await;
            Ok(())
        }
        Err(error) => {
            // Put the original back. If even that fails the backup is still
            // there under a name that says what it is.
            if fs.rename(&backup, target).await.is_err() {
                return Err(error.context(format!("The original was kept as {backup}")));
            }
            Err(error)
        }
    }
}

fn backup_name(target: &str) -> String {
    let (dir, name) = target.rsplit_once('/').unwrap_or(("", target));
    format!("{dir}/.{name}.{}.bak", uuid::Uuid::new_v4())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Files by path, with a rename that can be told to fail for one target.
    #[derive(Default)]
    struct Memory {
        files: RefCell<HashMap<String, String>>,
        dirs: RefCell<Vec<String>>,
        refuse_from: Option<String>,
    }

    impl Memory {
        fn with(files: &[(&str, &str)]) -> Self {
            Self {
                files: RefCell::new(
                    files
                        .iter()
                        .map(|(p, c)| (p.to_string(), c.to_string()))
                        .collect(),
                ),
                ..Self::default()
            }
        }

        fn read(&self, path: &str) -> Option<String> {
            self.files.borrow().get(path).cloned()
        }
    }

    impl RemoteFs for Memory {
        async fn exists(&self, path: &str) -> bool {
            self.files.borrow().contains_key(path) || self.dirs.borrow().iter().any(|d| d == path)
        }
        async fn is_dir(&self, path: &str) -> Result<bool> {
            Ok(self.dirs.borrow().iter().any(|d| d == path))
        }
        async fn rename(&self, from: &str, to: &str) -> Result<()> {
            if self.refuse_from.as_deref() == Some(from) {
                return Err(anyhow!("cross-device rename"));
            }
            let mut files = self.files.borrow_mut();
            let content = files.remove(from).ok_or_else(|| anyhow!("no such file"))?;
            files.insert(to.to_string(), content);
            Ok(())
        }
        async fn remove(&self, path: &str) -> Result<()> {
            self.files.borrow_mut().remove(path);
            Ok(())
        }
    }

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn replacing_puts_the_new_file_in_place_and_leaves_no_backup() {
        let fs = Memory::with(&[("/d/a", "old"), ("/d/.a.part", "new")]);
        run(install(&fs, "/d/.a.part", "/d/a", true)).unwrap();
        assert_eq!(fs.read("/d/a").as_deref(), Some("new"));
        assert_eq!(fs.files.borrow().len(), 1, "backup and part are gone");
    }

    #[test]
    fn a_failed_rename_leaves_the_original_in_place() {
        let mut fs = Memory::with(&[("/d/a", "old"), ("/d/src", "new")]);
        fs.refuse_from = Some("/d/src".to_string());
        assert!(run(install(&fs, "/d/src", "/d/a", true)).is_err());
        assert_eq!(fs.read("/d/a").as_deref(), Some("old"));
        assert_eq!(
            fs.read("/d/src").as_deref(),
            Some("new"),
            "the source is untouched"
        );
        assert_eq!(fs.files.borrow().len(), 2, "no stray backup");
    }

    #[test]
    fn without_replace_nothing_is_touched() {
        let fs = Memory::with(&[("/d/a", "old"), ("/d/src", "new")]);
        assert!(run(install(&fs, "/d/src", "/d/a", false)).is_err());
        assert_eq!(fs.read("/d/a").as_deref(), Some("old"));
        assert_eq!(fs.read("/d/src").as_deref(), Some("new"));
    }

    #[test]
    fn a_folder_is_never_replaced() {
        let fs = Memory::with(&[("/d/src", "new")]);
        fs.dirs.borrow_mut().push("/d/a".to_string());
        assert!(run(install(&fs, "/d/src", "/d/a", true)).is_err());
        assert_eq!(fs.read("/d/src").as_deref(), Some("new"));
    }

    #[test]
    fn a_free_target_is_a_plain_rename() {
        let fs = Memory::with(&[("/d/src", "new")]);
        run(install(&fs, "/d/src", "/d/a", false)).unwrap();
        assert_eq!(fs.read("/d/a").as_deref(), Some("new"));
    }
}
