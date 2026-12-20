//! Reading and writing a remote file as text, for the editor.
//!
//! Separate from `sftp_ops.rs`, which transfers: there the content passes in
//! pieces and never whole in memory; here it has to be whole, because that is
//! what gets edited. That is exactly why there is a ceiling.

use anyhow::{anyhow, Result};
use tokio::io::AsyncReadExt;

use super::Backend;

/// The largest file the editor opens.
///
/// Two mebibytes. The editor loads everything into memory and redoes the
/// highlighting of the whole file on every key: on a one-gigabyte
/// `access.log` that is not slow, it is unusable, and the user would find out
/// by freezing the window. Refusing with a reason is better than accepting
/// and failing.
pub const EDITOR_MAX_BYTES: u64 = 2 * 1024 * 1024;

impl Backend {
    /// Reads a remote file as text.
    pub fn sftp_read_text(&self, session_id: &str, path: &str) -> Result<String> {
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();

        let bytes = self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // The size is checked BEFORE reading, so as not to drag in a
            // gigabyte only to then say it was too big.
            if let Ok(meta) = sftp.metadata(target.clone()).await {
                if !meta.is_regular() {
                    return Err(anyhow!("This is not a regular file"));
                }
                if meta.size.unwrap_or(0) > EDITOR_MAX_BYTES {
                    return Err(anyhow!("File too large for the editor (limit 2 MiB)"));
                }
            }

            // And checked on the BYTES too. `stat` may not answer, or may
            // lie: `/dev/zero` declares size zero and delivers forever, and a
            // hostile server fills memory until it brings the application
            // down — and the vault with it.
            let mut file = sftp.open(target).await?;
            let mut buffer = Vec::new();
            tokio::io::AsyncReadExt::take(&mut file, EDITOR_MAX_BYTES + 1)
                .read_to_end(&mut buffer)
                .await?;

            if buffer.len() as u64 > EDITOR_MAX_BYTES {
                return Err(anyhow!("File too large for the editor (limit 2 MiB)"));
            }

            Ok::<Vec<u8>, anyhow::Error>(buffer)
        })?;

        // Text that is not UTF-8 is refused instead of patched: saving a
        // file after swapping the unreadable bytes for `?` would silently
        // destroy the part the editor could not read.
        String::from_utf8(bytes)
            .map_err(|_| anyhow!("This file is not UTF-8 text; the editor does not open binary"))
    }

    /// Writes the text back to the remote file.
    pub fn sftp_write_text(&self, session_id: &str, path: &str, contents: &str) -> Result<()> {
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();
        let bytes = contents.as_bytes().to_vec();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            sftp.write(target, &bytes).await?;
            Ok(())
        })
    }
}
