//! Automatic synchronization preference, in `auto_sync.bin`.
//!
//! Its own file because the local format is positional: one more field in
//! `AppSettings` would invalidate the existing vaults. Encrypted like the others,
//! even though it is a boolean, so the disk says nothing about the vault.

use super::*;
use crate::constants::AUTO_SYNC_FILE_NAME;

impl VaultManager {
    fn auto_sync_path(&self) -> PathBuf {
        self.storage_root.join(AUTO_SYNC_FILE_NAME)
    }

    /// Synchronize by itself while the vault is open. With no file, on.
    pub fn auto_sync_enabled(&self) -> Result<bool> {
        let path = self.auto_sync_path();
        if !path.exists() {
            return Ok(true);
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(AUTO_SYNC_FILE_NAME, ""),
            AUTO_SYNC_FILE_NAME,
        )
    }

    pub fn set_auto_sync(&mut self, enabled: bool) -> Result<()> {
        self.assert_unlocked()?;
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            &enabled,
            &key,
            &self.aad_for(AUTO_SYNC_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.auto_sync_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use tempfile::tempdir;

    #[test]
    fn auto_sync_starts_on_and_survives_a_persist() {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("auto"));
        vault.init("senha-mestra-longa".to_string()).expect("init");
        assert!(vault.auto_sync_enabled().expect("default"));

        vault.set_auto_sync(false).expect("switch off");
        vault.persist().expect("persist");
        assert!(!vault.auto_sync_enabled().expect("switched off survives"));
    }
}
