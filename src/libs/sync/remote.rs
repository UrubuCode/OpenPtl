use anyhow::{Context, Result};
use uuid::Uuid;

use super::store::{RemoteFile, RemoteStore};
use crate::constants::{REMOTE_HEADER_PREFIX, REMOTE_SNAPSHOT_PREFIX};
use crate::libs::mutations::RemoteHeader;

/// Layout of the remote folder.
///
/// - `header.bin` — salt and verifier of the master key, written once.
/// - `snapshot-<uuidv7>.bin` — the complete state, published on compaction.
/// - `<uuidv7>.bin` — a batch of mutations, immutable.
///
/// Batches have an opaque name on purpose: prefixing them with the device
/// would tell Google how many devices exist and which one changes the most.
/// The snapshot prefix is the only concession — without it, finding the
/// snapshot would force downloading the whole folder on every sync.
/// Names that only the previous scheme — one fixed file per area — produced.
///
/// The mutation log never generates any of them: a batch is a UUID, the
/// snapshot has its own prefix and the header is `header.bin`. Finding one of
/// these is proof that it is left over from before, and so it can be deleted
/// without ambiguity — unlike a file that merely does not decrypt, which may
/// belong to another master key.

#[derive(Debug, Default)]
pub(crate) struct RemoteLayout {
    /// Published headers, from oldest to newest by name.
    pub(crate) headers: Vec<RemoteFile>,
    pub(crate) snapshots: Vec<RemoteFile>,
    pub(crate) batches: Vec<RemoteFile>,
}

impl RemoteLayout {
    pub(crate) fn classify(files: Vec<RemoteFile>) -> Self {
        let mut layout = Self::default();

        for file in files {
            let name = file.file_name().to_string();
            if name.starts_with(REMOTE_HEADER_PREFIX) {
                layout.headers.push(file);
            } else if name.starts_with(REMOTE_SNAPSHOT_PREFIX) {
                layout.snapshots.push(file);
            } else {
                layout.batches.push(file);
            }
        }

        // A UUIDv7 in the name gives approximate ordering by creation, which only
        // serves to pick the most recent snapshot and to debug. The order that
        // counts in the application is the logical clock's, inside the payload.
        layout
            .snapshots
            .sort_by(|a, b| a.file_name().cmp(b.file_name()));
        layout
            .batches
            .sort_by(|a, b| a.file_name().cmp(b.file_name()));
        layout
    }
}

/// Ensures the remote folder has the header. Without it a new device cannot
/// derive the same key and would not open any batch.
pub(crate) async fn ensure_remote_header(
    store: &dyn RemoteStore,
    folder: &str,
    layout: &RemoteLayout,
    header: &RemoteHeader,
) -> Result<()> {
    // Publish when there is no header OR when the most recent one no longer
    // matches the local one. This is how a password change reaches the other
    // devices: without it the remote header kept the old wrapping, and a new
    // device needed the previous password forever.
    if let Some(newest) = layout.headers.last() {
        if let Ok(remote) = read_remote_header(store, newest).await {
            if remote.wrapped_key.ciphertext == header.wrapped_key.ciphertext
                && remote.kdf == header.kdf
            {
                return Ok(());
            }
        }
    }

    let bytes = serde_json::to_vec(header).context("Failed to serialize the remote header")?;
    store
        .create(
            folder,
            &format!("{}{}.bin", REMOTE_HEADER_PREFIX, Uuid::now_v7()),
            bytes,
        )
        .await?;
    Ok(())
}

pub(crate) async fn read_remote_header(
    store: &dyn RemoteStore,
    file: &RemoteFile,
) -> Result<RemoteHeader> {
    let bytes = store.download(file).await?;
    serde_json::from_slice(&bytes).context("Invalid remote header")
}

pub(crate) fn batch_id_from_name(name: &str) -> Option<Uuid> {
    Uuid::parse_str(name.strip_suffix(".bin")?).ok()
}

pub(crate) fn snapshot_id_from_name(name: &str) -> Option<Uuid> {
    let trimmed = name
        .strip_prefix(REMOTE_SNAPSHOT_PREFIX)?
        .strip_suffix(".bin")?;
    Uuid::parse_str(trimmed).ok()
}
