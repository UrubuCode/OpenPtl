//! What dropping a remote file somewhere does: copy between two servers, or
//! move inside one.
//!
//! Neither goes through a shell, and no path is ever put in a command: both are
//! SFTP requests with the path as a parameter. The name that ends up in the
//! destination folder is the last segment of a path the SOURCE server sent, so
//! it is checked here (`drop_name`) and cannot carry `..` or a separator out
//! of the folder it was dropped on.
//!
//! Nothing here overwrites by accident. `replace` is false until the person
//! answered the question the interface asked, and a copy is written under a
//! temporary name and renamed into place, so a connection that dies halfway
//! leaves no half file under the real name.

use anyhow::{anyhow, Result};
use tokio::io::{copy, AsyncWriteExt};

use super::Backend;

impl Backend {
    /// Whether something already lives at a remote path.
    pub fn sftp_exists(&self, session_id: &str, path: &str) -> Result<bool> {
        let session = self.sftp_session(session_id)?;
        let path = path.to_string();
        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            Ok(sftp.try_exists(path).await.unwrap_or(false))
        })
    }

    /// Copies one file from a server to a folder of another (or the same).
    /// Returns the path it was written to.
    ///
    /// Streams between the two channels: nothing is staged on this computer and
    /// nothing is read whole into memory.
    pub fn sftp_copy_between(
        &self,
        from_session: &str,
        from_path: &str,
        to_session: &str,
        to_dir: &str,
        replace: bool,
    ) -> Result<String> {
        super::sftp_ops::refuse_relative(from_path)?;
        let name = drop_name(from_path)?;
        let target = super::sftp_ops::join_remote(to_dir, &name);
        let temporary =
            super::sftp_ops::join_remote(to_dir, &format!(".{name}.{}.part", uuid::Uuid::new_v4()));

        let source = self.sftp_session(from_session)?;
        let sink = self.sftp_session(to_session)?;
        let (from, final_path, part) = (from_path.to_string(), target.clone(), temporary);

        self.runtime.block_on(async move {
            let from_sftp = source.open_sftp().await?;
            let to_sftp = sink.open_sftp().await?;

            if from_sftp.metadata(from.clone()).await?.is_dir() {
                return Err(anyhow!("Folders cannot be copied between servers yet"));
            }
            clear_target(&to_sftp, &final_path, replace).await?;

            let written: Result<()> = async {
                let mut reader = from_sftp.open(from.clone()).await?;
                let mut writer = to_sftp.create(part.clone()).await?;
                copy(&mut reader, &mut writer).await?;
                // Closing is what flushes: the rename below must not run ahead
                // of the last write.
                writer.shutdown().await?;
                to_sftp.rename(part.clone(), final_path.clone()).await?;
                Ok(())
            }
            .await;

            if written.is_err() {
                let _ = to_sftp.remove_file(part).await;
            }
            written
        })?;

        Ok(target)
    }

    /// Moves a file or folder into another folder of the same server.
    ///
    /// A rename: nothing is copied, and a folder moves whole. Returns the new path.
    pub fn sftp_move_into(
        &self,
        session_id: &str,
        from_path: &str,
        to_dir: &str,
        replace: bool,
    ) -> Result<String> {
        super::sftp_ops::refuse_relative(from_path)?;
        let name = drop_name(from_path)?;
        let target = super::sftp_ops::join_remote(to_dir, &name);
        let session = self.sftp_session(session_id)?;
        let (from, to) = (from_path.to_string(), target.clone());

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            clear_target(&sftp, &to, replace).await?;
            sftp.rename(from, to).await?;
            Ok::<(), anyhow::Error>(())
        })?;
        Ok(target)
    }
}

/// Makes room at `target`, or refuses.
///
/// Without `replace`, anything there is a refusal. With it, only a FILE is
/// removed: replacing a folder would delete a tree, and that is never what a
/// drop is asked to do.
pub(super) async fn clear_target(
    sftp: &russh_sftp::client::SftpSession,
    target: &str,
    replace: bool,
) -> Result<()> {
    if !sftp.try_exists(target.to_string()).await.unwrap_or(false) {
        return Ok(());
    }
    if !replace {
        return Err(anyhow!("Something with that name already exists"));
    }
    if sftp.metadata(target.to_string()).await?.is_dir() {
        return Err(anyhow!("A folder with that name already exists"));
    }
    sftp.remove_file(target.to_string()).await?;
    Ok(())
}

/// The name a dropped item keeps, refused if it is not a plain name.
///
/// Slashes are impossible (it is the last segment), but `.`, `..`, an empty
/// name and control characters (a newline in a name is how a listing lies to
/// the person reading it) are not.
pub(crate) fn drop_name(path: &str) -> Result<String> {
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    if name.is_empty() || name == "." || name == ".." || name.chars().any(|ch| ch.is_control()) {
        return Err(anyhow!("That name cannot be used as a destination"));
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_name_is_only_ever_the_last_segment() {
        assert_eq!(drop_name("/var/log/syslog").unwrap(), "syslog");
        assert_eq!(drop_name("/home/dani/").unwrap(), "dani");
        assert_eq!(drop_name("../../etc/shadow").unwrap(), "shadow");
    }

    #[test]
    fn a_name_that_could_climb_or_lie_is_refused() {
        for bad in [
            "/",
            "..",
            "/a/..",
            ".",
            "",
            "/tmp/line\nbreak",
            "/tmp/tab\there",
            "/tmp/nul\0",
        ] {
            assert!(drop_name(bad).is_err(), "{bad:?} must be refused");
        }
    }
}
