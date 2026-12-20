//! Sync session: the proof of possession of an unlocked vault.
//!
//! Separate from `mutations` because it is another subject — and because that file
//! went past the 500-line limit.

use super::*;
use crate::libs::mutations::RemoteHeader;

impl VaultManager {
    /// Opens a sync session, proving possession of this unlocked vault.
    ///
    /// The network never runs with the lock in hand: the facade takes the session, releases
    /// the lock and only goes back to it to apply the result — but now every
    /// return trip goes through `authorize`.
    pub fn begin_sync(&self) -> Result<SyncSession> {
        let guard = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Vault is locked"))?;

        Ok(SyncSession {
            id: guard.id,
            vault_id: self.vault_id(),
            key: self.remote_object_key()?,
            header: self.remote_header()?,
            cancel: guard.token(),
        })
    }

    /// Where synchronization stopped: what has already been seen and what the base is.
    pub fn sync_cursor(&self, session: &SyncSession) -> Result<SyncCursor> {
        self.authorize(session)?;
        let store = self.read_mutation_store()?;
        Ok(SyncCursor {
            seen: store.applied_files.clone(),
            base_snapshot: store.base_snapshot,
        })
    }

    /// Cancels the round in flight without locking the vault.
    ///
    /// Swaps the guard for a new one: the old token is cancelled, bringing down the
    /// round, and the next round starts with a clean token. The previous version
    /// used a global flag that `fetch_remote` never cleared, so after
    /// a cancellation every round with something to download died.
    pub fn cancel_sync(&mut self) {
        if self.runtime.session.is_some() {
            self.runtime.session = Some(SessionGuard::new());
        }
    }

    /// Refuses a session that no longer belongs to this unlocked vault.
    ///
    /// It is the single point that prevents mixing between vaults: switching vaults or
    /// locking swaps (or erases) the runtime's session, and any write from an
    /// old round is rejected before touching the disk.
    pub(crate) fn authorize(&self, session: &SyncSession) -> Result<()> {
        if session.cancel.is_cancelled() {
            return Err(anyhow!("Sync round cancelled"));
        }
        let current = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Vault was locked during sync"))?;
        if current.id != session.id || self.vault_id() != session.vault_id {
            return Err(anyhow!("Vault was switched during sync"));
        }
        Ok(())
    }

    /// Header published on Drive.
    ///
    /// It carries the KDF parameters and the wrapped master key: without them a
    /// new device does not reach the same key. The wrapper is the same one that is in the
    /// local header, so Drive gains nothing that the disk did not already give.
    pub fn remote_header(&self) -> Result<RemoteHeader> {
        let local = self.read_openptl_file()?;
        Ok(RemoteHeader {
            // The header did not change: bumping the version here would shut out whoever still reads it.
            schema_version: crate::constants::MUTATION_LOGIN_SCHEMA_VERSION,
            kdf: local.kdf,
            wrapped_key: local.wrapped_key,
            created_at: local.created_at,
        })
    }

    /// Checks the master password against the remote header, before downloading
    /// anything. Unwrapping the master key IS the verification.
    pub fn password_matches_header(
        vault_id: &str,
        header: &RemoteHeader,
        password: &str,
    ) -> Result<bool> {
        let wrapping = derive_wrapping_key(password.trim(), &header.kdf)?;
        Ok(unwrap_master_key(&wrapping, &header.wrapped_key, vault_id, &header.kdf).is_ok())
    }
}

/// Proven possession of an unlocked vault, required by every sync
/// operation.
///
/// Before, the round carried only a copy of the data (`SyncContext`) and found
/// the vault again through the mutex several times. Switching vaults in the middle of the round made
/// A's batches be materialized in B, and B's queue go up to A's folder
/// encrypted with A's key. The `id` here is checked against the vault's on every
/// call: an expired session aborts without writing anything.
///
/// No `Clone` or `Debug` on purpose: the master key is inside.
pub struct SyncSession {
    id: uuid::Uuid,
    /// Vault this session belongs to. It is the name of the local directory and of the
    /// remote folder, which keeps both sides aligned without another record.
    pub vault_id: String,
    pub key: Zeroizing<[u8; 32]>,
    pub header: RemoteHeader,
    /// Cancelled when the vault locks or is switched.
    pub cancel: CancelToken,
}

/// The part of the sync state that the round reads to build the request.
#[derive(Debug, Clone, Default)]
pub struct SyncCursor {
    pub seen: std::collections::BTreeSet<String>,
    pub base_snapshot: Option<uuid::Uuid>,
}
