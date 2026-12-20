//! Steps of a round, written against the `RemoteStore`.
//!
//! Nothing here knows whether the destination is Drive, GitHub or a test's
//! memory: the `SyncManager` resolves the storage and calls these steps.

use super::*;

/// What a read of the remote destination brought.
#[derive(Debug, Default)]
pub struct RemoteFetch {
    /// Every snapshot not yet seen, in listing order.
    pub snapshots: Vec<(String, RemoteSnapshot)>,
    pub batches: Vec<(String, MutationBatch)>,
    /// How many batches exist there, to decide whether it is time to compact.
    pub remote_batch_count: usize,
    /// Files that did not open with the current key. They are recorded as
    /// seen so they are not downloaded again on every round.
    pub unreadable: Vec<String>,
}

/// A folder that has to exist for the step to go on.
async fn required_folder(store: &dyn RemoteStore, vault_id: &str) -> Result<String> {
    store
        .ensure_vault_folder(vault_id, true)
        .await?
        .ok_or_else(|| anyhow!("Failed to prepare the vault's remote folder"))
}

async fn read_layout(store: &dyn RemoteStore, folder: &str) -> Result<RemoteLayout> {
    Ok(RemoteLayout::classify(store.list(folder).await?))
}

/// Downloads what has not been seen yet and hands it to the vault to apply.
///
/// Only the files whose remote id is unknown are downloaded. The id is
/// stable, so the name can be opaque and still nobody transfers the same
/// batch twice.
pub(crate) async fn fetch_remote(
    store: &dyn RemoteStore,
    reporter: &Reporter,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    seen: &BTreeSet<String>,
) -> Result<RemoteFetch> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(RemoteFetch::default());
    };

    let layout = read_layout(store, &folder).await?;
    let mut fetch = RemoteFetch {
        remote_batch_count: layout.batches.len(),
        ..RemoteFetch::default()
    };

    // ALL the snapshots not yet seen, not just the most recent one.
    //
    // Two devices cross the compaction threshold together — the threshold is
    // global —, so A publishes S1 covering a batch `x` and deletes `x.bin`,
    // while B publishes S2 without `x`. Reading only the most recent one, S1 was
    // never read by anyone and the next compaction deleted it as obsolete:
    // `x` came to exist only on A. Since `adopt` now merges, reading all of them
    // is cheap and independent of order.
    for meta in &layout.snapshots {
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }
        if seen.contains(&meta.id) {
            continue;
        }

        let bytes = store.download(meta).await?;
        let snapshot: RemoteSnapshot = match decrypt_remote_blob(
            &bytes,
            key,
            &remote_aad(vault_id, RemoteObjectKind::Snapshot),
        ) {
            Ok(value) => value,
            Err(_) => {
                fetch.unreadable.push(meta.id.clone());
                continue;
            }
        };

        // The file name is chosen by whoever writes to the folder; the
        // `snapshot_id` comes from inside the payload, authenticated by the AEAD.
        // Requiring them to match is what prevents republishing an old snapshot
        // under a larger name so that it looks like the most recent one.
        match snapshot_id_from_name(meta.file_name()) {
            Some(named) if named == snapshot.snapshot_id => {
                fetch.snapshots.push((meta.id.clone(), snapshot));
            }
            _ => fetch.unreadable.push(meta.id.clone()),
        }
    }

    let missing: Vec<_> = layout
        .batches
        .iter()
        .filter(|file| !seen.contains(&file.id))
        .collect();

    let total = missing.len();
    report_progress(reporter, "downloading", None, 0, total);
    for (index, file) in missing.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }
        let bytes = store.download(file).await?;
        let aad = remote_aad(vault_id, RemoteObjectKind::Batch);

        // In two steps. Decrypting and reading only the version separates "not mine
        // or corrupted" from "from a version I do not understand yet". Before,
        // the two failures were the same, and a batch of a future version went
        // to "seen forever": after updating the application, the
        // device never read it again.
        match decrypt_remote_blob::<SchemaProbe>(&bytes, key, &aad) {
            Ok(probe) if probe.schema_version > MUTATION_SCHEMA_VERSION => {
                return Err(anyhow!("sync_requires_update"));
            }
            Ok(_) => match decrypt_remote_blob::<MutationBatch>(&bytes, key, &aad) {
                Ok(batch) => fetch.batches.push((file.id.clone(), batch)),
                // Same version and it still does not decode: the file is
                // corrupted. It goes to quarantine, not to forever.
                Err(_) => fetch.unreadable.push(file.id.clone()),
            },
            // It did not open even to read the version: another master key, or
            // corrupted, or an upload caught halfway.
            Err(_) => fetch.unreadable.push(file.id.clone()),
        }
        report_progress(reporter, "downloading", None, index + 1, total);
    }

    report_progress(reporter, "complete", None, total, total);
    Ok(fetch)
}

/// Prepares the upload destination: resolves the folder and ensures the header.
///
/// Separate from the upload itself so that the facade can confirm each batch
/// right after uploading it. The previous version used `?` inside the loop: if
/// the fifth upload failed, the four before it were not confirmed and
/// went up duplicated on the next round.
pub(crate) async fn prepare_push(
    store: &dyn RemoteStore,
    vault_id: &str,
    header: &RemoteHeader,
) -> Result<String> {
    let folder = required_folder(store, vault_id).await?;
    let layout = read_layout(store, &folder).await?;
    ensure_remote_header(store, &folder, &layout, header).await?;
    Ok(folder)
}

/// Uploads a batch and returns the id of the file created — it is what the vault records
/// so as not to download back what it has just published itself.
pub(crate) async fn push_batch(
    store: &dyn RemoteStore,
    folder: &str,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    batch: &MutationBatch,
) -> Result<String> {
    if cancel.is_cancelled() {
        return Err(anyhow!("sync_cancelled"));
    }
    let bytes = encrypt_remote_blob(batch, key, &remote_aad(vault_id, RemoteObjectKind::Batch))?;
    let created = store.create(folder, &batch.file_name(), bytes).await?;
    Ok(created.id)
}

/// Publishes a snapshot and deletes the batches it summarizes.
///
/// Pruning is safe because the snapshot is the complete state: a device that
/// fell behind adopts the snapshot and resends what it still had in the
/// queue, which the logical clock reconciles.
pub(crate) async fn compact(
    store: &dyn RemoteStore,
    reporter: &Reporter,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    snapshot: &RemoteSnapshot,
    absorbed: &BTreeSet<String>,
) -> Result<String> {
    let folder = required_folder(store, vault_id).await?;

    // Compaction also checks: before, it was the only step that ignored
    // cancellation and went on publishing a snapshot after the request to stop.
    if cancel.is_cancelled() {
        return Err(anyhow!("sync_cancelled"));
    }

    let layout = read_layout(store, &folder).await?;

    let bytes = encrypt_remote_blob(
        snapshot,
        key,
        &remote_aad(vault_id, RemoteObjectKind::Snapshot),
    )?;
    let created = store.create(&folder, &snapshot.file_name(), bytes).await?;

    // Only what THIS device provably absorbed.
    //
    // Before, the choice was by file name — which whoever writes to the folder
    // controls — and the obsolete snapshots were "all but the last of my
    // listing", including those this device never merged. Two devices
    // compacting at the same time made one delete the other's snapshot
    // before anyone read it, and the batch that only that snapshot
    // covered vanished.
    //
    // `absorbed` are remote file ids that the journal recorded as
    // applied: they do not depend on a name and cannot be forged from outside.
    let removable: Vec<_> = layout
        .batches
        .iter()
        .chain(layout.snapshots.iter())
        .filter(|file| file.id != created.id && absorbed.contains(&file.id))
        .collect();

    let total = removable.len();
    report_progress(reporter, "compacting", None, 0, total);
    for (index, file) in removable.iter().enumerate() {
        store.delete(&folder, file).await?;
        report_progress(reporter, "compacting", None, index + 1, total);
    }
    report_progress(reporter, "complete", None, total, total);

    Ok(created.id)
}

/// Says whether there is a vault at the destination and returns the header, which carries the salt
/// needed to validate the master password on a new device.
pub(crate) async fn probe(store: &dyn RemoteStore, vault_id: &str) -> Result<Option<RemoteHeader>> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(None);
    };

    let layout = read_layout(store, &folder).await?;
    // From newest to oldest: the current password opens the newest.
    let Some(file) = layout.headers.last() else {
        return Ok(None);
    };

    read_remote_header(store, file).await.map(Some)
}

/// Deletes everything the vault has at the destination, and the folder last.
pub(crate) async fn delete_backup(store: &dyn RemoteStore, vault_id: &str) -> Result<()> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(());
    };

    for file in store.list(&folder).await? {
        store.delete(&folder, &file).await?;
    }

    store.delete_folder(&folder).await
}
