//! Preferência de sincronização automática, em `auto_sync.bin`.
//!
//! Arquivo próprio porque o formato local é posicional: um campo a mais em
//! `AppSettings` invalidaria os cofres existentes. Cifrado como os demais,
//! mesmo sendo um booleano, para o disco não dizer nada sobre o cofre.

use super::*;
use crate::constants::AUTO_SYNC_FILE_NAME;

impl VaultManager {
    fn auto_sync_path(&self) -> PathBuf {
        self.storage_root.join(AUTO_SYNC_FILE_NAME)
    }

    /// Sincronizar sozinho com o cofre aberto. Sem arquivo, ligado.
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
        assert!(vault.auto_sync_enabled().expect("padrao"));

        vault.set_auto_sync(false).expect("desligar");
        vault.persist().expect("persist");
        assert!(!vault.auto_sync_enabled().expect("desligado sobrevive"));
    }
}
