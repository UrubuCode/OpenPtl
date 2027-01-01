//! Copying a file from one server to another without it passing
//! through the application that asked.
//!
//! This exists because `read_file` and `write_file` are the wrong tool
//! for moving a file, even though both work. They carry base64 in 32 KiB
//! pieces, so every byte enters the asking program's context on the way
//! out and leaves it again on the way in: an 88 KB dump between two
//! servers of the same vault costs around 270 thousand tokens, and the
//! program has to reproduce 120 KB of base64 without dropping a
//! character. A slip is silent until the hash at the end disagrees,
//! after the whole effort is already spent.
//!
//! The alternative people reach for is worse: install a temporary public
//! key in the source server's `authorized_keys` and `scp` between the
//! machines. That changes access configuration on a live server to make
//! up for a missing verb.
//!
//! So the bytes go through OpenPtl, in pieces, and the answer carries the
//! size and a SHA-256 so the caller can check what landed without
//! reading it back.

use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use serde_json::json;

use super::connections::Stop;
use super::files::{part_of, CHUNK};
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{describe, Answer, Client, Refusal, NO_CONNECTION};
use super::AgentLink;
use crate::libs::cancel::CancelToken;
use crate::permissions;

/// What landed at the destination.
pub(super) struct Copied {
    pub bytes: u64,
    /// Lowercase hex SHA-256 of everything written.
    pub digest: String,
}

/// Streams `from_path` on one server into `to_path` on another.
///
/// Written to a part file and renamed at the end, as uploads are: a
/// transfer cut halfway must not leave something at the real path that
/// looks like the finished file.
///
/// The hash is computed over what is written, not over what is read.
/// They are the same bytes, but hashing the write side is what makes the
/// answer evidence about the destination rather than about the source.
pub(super) async fn copy(
    from: &SftpSession,
    to: &SftpSession,
    from_path: &str,
    to_path: &str,
    cancel: &CancelToken,
) -> Result<Copied, Refusal> {
    let mut source = from
        .open(from_path.to_string())
        .await
        .map_err(|error| Refusal(format!("Could not open {from_path}: {error}")))?;

    let part = part_of(to_path);
    let flags = OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE;
    // No mode, so the destination server applies the account's umask and
    // the file lands with ordinary permissions, never executable. Making
    // a copy must not become a way to get the execute bit that `chmod` is
    // gated behind.
    let mut sink = to
        .open_with_flags(part.clone(), flags)
        .await
        .map_err(|error| Refusal(format!("Could not create {part}: {error}")))?;

    let mut buffer = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;

    loop {
        if cancel.is_cancelled() {
            // The part file stays behind on purpose: deleting it needs
            // another round trip to a server the person may have just
            // revoked, and a `.openptl-part` is recognisable for what it
            // is.
            return Err(Refusal::from("The copy was cancelled."));
        }
        let read = source
            .read(&mut buffer)
            .await
            .map_err(|error| Refusal(format!("Could not read {from_path}: {error}")))?;
        if read == 0 {
            break;
        }
        let piece = &buffer[..read];
        sink.write_all(piece)
            .await
            .map_err(|error| Refusal(format!("Could not write {part}: {error}")))?;
        hasher.update(piece);
        bytes += read as u64;
    }

    // Closing is what flushes. The rename must not run ahead of the last
    // bytes reaching the disk, or the finished name would appear over an
    // incomplete file.
    sink.shutdown()
        .await
        .map_err(|error| Refusal(format!("Could not finish {part}: {error}")))?;
    drop(sink);

    // Remove first: SFTP rename fails when the destination exists, so
    // without this a second copy over the same path would leave the part
    // file behind, change nothing, and report success.
    let _ = to.remove_file(to_path.to_string()).await;
    to.rename(part.clone(), to_path.to_string())
        .await
        .map_err(|error| Refusal(format!("Could not put {part} in place: {error}")))?;

    Ok(Copied {
        bytes,
        digest: hex(&hasher.finalize()),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl AgentLink {
    /// Copy between two connections this application already holds.
    ///
    /// **Both ends are checked, separately.** Reading needs
    /// `connections.sftp.read` on the source and writing needs
    /// `connections.sftp.write` on the destination, each against that
    /// connection's own row: `effective = the grant ∩ the row`. A single
    /// check on either end would let read-only access to one server
    /// become a way to write to it, or write access to one become a way
    /// to read another.
    ///
    /// No new scope. A verb that asked for one of its own would be a
    /// third thing to tick for something the two existing permissions
    /// already describe exactly.
    ///
    /// One question for the pair, naming both servers and both paths.
    /// Asking twice would show two dialogs for one decision, and the
    /// person answering the second would have already allowed the first.
    pub(super) async fn copy_between(
        &self,
        client: &Client,
        from: &str,
        from_path: &str,
        to: &str,
        to_path: &str,
        call: CancelToken,
    ) -> Answer {
        if from == to {
            // Same server: that is `rename_path`, or a command. Allowing
            // it here would open a second SFTP channel on one connection
            // and deadlock against `busy`.
            return Err(Refusal::from(
                "Both ends are the same connection. Use rename_path, or run cp.",
            ));
        }
        let source = self.connections.get(from, client.id).ok_or(NO_CONNECTION)?;
        let sink = self.connections.get(to, client.id).ok_or(NO_CONNECTION)?;

        let scopes = [permissions::SFTP_READ, permissions::SFTP_WRITE];
        self.require(client, &scopes, call.clone()).await?;

        self.still_released(client, &source.profile, source.mode, permissions::SFTP_READ)?;
        self.still_released(client, &sink.profile, sink.mode, permissions::SFTP_WRITE)?;

        // Confirmed unless BOTH ends were set free. One free end is not
        // consent for the pair: "allow all" was answered about that
        // server, not about a file leaving it for another.
        if !source.is_free() || !sink.is_free() {
            let (_, signal) = self.grant_of(client)?;
            let stop = Stop {
                call: call.clone(),
                access: self.cut_signal(),
                vault: signal,
            };
            let detail = format!(
                "Copy {from_path} to {to_path} on {}",
                describe(&sink.profile)
            );
            self.questions
                .ask(
                    QuestionKind::Command(detail),
                    &describe(&source.profile),
                    &client.agent,
                    &client.key,
                    ASK_LIMIT,
                    &stop,
                )
                .await?;
        }

        // Both channels held for the whole transfer, in a fixed order by
        // connection id. Locking in call order would deadlock two copies
        // that cross: A→B holding A and waiting for B while B→A holds B
        // and waits for A.
        let (first, second) = if from < to {
            (&source, &sink)
        } else {
            (&sink, &source)
        };
        let _first = first.busy.lock().await;
        let _second = second.busy.lock().await;

        let reading = source
            .session
            .open_sftp()
            .await
            .map_err(|error| Refusal(format!("Could not open SFTP on the source: {error}")))?;
        let writing =
            sink.session.open_sftp().await.map_err(|error| {
                Refusal(format!("Could not open SFTP on the destination: {error}"))
            })?;

        let cut = self.cut_signal();
        let done = copy(&reading, &writing, from_path, to_path, &call).await;
        drop(cut);
        let copied = done?;

        Ok(json!({
            "from": from_path,
            "to": to_path,
            "bytes": copied.bytes,
            "sha256": copied.digest,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digest_is_lowercase_hex_of_the_content() {
        let mut hasher = Sha256::new();
        hasher.update(b"openptl");
        let digest = hex(&hasher.finalize());
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|value| value.is_ascii_hexdigit()));
        assert_eq!(digest, digest.to_lowercase());
    }

    /// The part file is derived from the DESTINATION, never the source.
    ///
    /// Deriving it from the source would put the temporary file next to
    /// the file being read, on a server the application may only hold
    /// read permission for.
    #[test]
    fn the_part_file_sits_beside_the_destination() {
        assert_eq!(part_of("/srv/novo.tar"), "/srv/novo.tar.openptl-part");
    }
}
