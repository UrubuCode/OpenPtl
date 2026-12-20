//! The vault's synchronization destination, in `sync_target.bin`.
//!
//! Each vault chooses a destination. The choice belongs to this device and does not travel through the
//! log: another device may join the same vault by another route, and the
//! repository name is not vault data.

use super::*;
use crate::constants::SYNC_TARGET_FILE_NAME;
use crate::libs::models::{SyncTarget, SyncTargetBinPayload};

impl VaultManager {
    fn sync_target_path(&self) -> PathBuf {
        self.storage_root.join(SYNC_TARGET_FILE_NAME)
    }

    /// Chosen destination. With no file it is Drive, which is what every vault
    /// prior to this choice already used.
    pub fn sync_target(&self) -> Result<SyncTarget> {
        Ok(self.read_sync_target()?.target)
    }

    /// Says whether the current destination still awaits this device's complete state.
    pub fn sync_needs_seed(&self) -> Result<bool> {
        Ok(self.read_sync_target()?.needs_seed)
    }

    /// Changes the destination. Really changing it marks the seeding: the new destination
    /// has none of what was already confirmed at the previous one.
    pub fn set_sync_target(&mut self, target: SyncTarget) -> Result<()> {
        self.assert_unlocked()?;
        let target = SyncTarget {
            repository: normalize_option(target.repository),
            ..target
        };

        let current = self.read_sync_target()?;
        let needs_seed = current.needs_seed || current.target != target;
        self.write_sync_target(&SyncTargetBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            target,
            needs_seed,
        })
    }

    /// The destination received the complete state.
    pub fn mark_sync_seeded(&mut self) -> Result<()> {
        let mut payload = self.read_sync_target()?;
        if !payload.needs_seed {
            return Ok(());
        }
        payload.needs_seed = false;
        self.write_sync_target(&payload)
    }

    fn read_sync_target(&self) -> Result<SyncTargetBinPayload> {
        let path = self.sync_target_path();
        if !path.exists() {
            return Ok(SyncTargetBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                ..SyncTargetBinPayload::default()
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(SYNC_TARGET_FILE_NAME, ""),
            SYNC_TARGET_FILE_NAME,
        )
    }

    fn write_sync_target(&self, payload: &SyncTargetBinPayload) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(SYNC_TARGET_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.sync_target_path(), &encrypted)
    }
}
