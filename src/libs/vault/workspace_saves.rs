//! Saved workspaces, in `workspaces.bin`.
//!
//! Modelled on `apps.bin`: encrypted JSON, local to this device, outside the
//! mutation log. Not on `sync_target.bin` or `agent_access.bin`, which are
//! positional bincode: a saved layout has no log behind it to rebuild from (the
//! thing that lets `groups.bin` survive a new field), so a positional file
//! would make every added field a lost layout. JSON records ignore fields
//! they do not know. Encrypted with the `LocalFile` subkey and an AAD binding
//! the file to this vault, so the SFTP folders in it travel with the vault's
//! protection and never sit in plaintext.

use super::*;
use crate::constants::WORKSPACE_SAVES_FILE_NAME;
use crate::libs::workspace_save::SavedFile;

impl VaultManager {
    /// Every record, raw. An absent file is an empty list.
    pub fn workspace_saves(&self) -> Result<SavedFile> {
        self.assert_unlocked()?;
        let path = self.workspace_saves_path();
        if !path.exists() {
            return Ok(SavedFile {
                version: CURRENT_PAYLOAD_VERSION,
                ..SavedFile::default()
            });
        }
        let key = self.local_file_key()?;
        let bytes =
            fs::read(&path).with_context(|| format!("Failed to read file {}", path.display()))?;
        decrypt_remote_blob(&bytes, &key, &self.aad_for(WORKSPACE_SAVES_FILE_NAME, ""))
            .context("Failed to decode workspaces.bin")
    }

    pub fn workspace_saves_write(&mut self, file: &SavedFile) -> Result<()> {
        self.assert_unlocked()?;
        let key = self.local_file_key()?;
        let aad = self.aad_for(WORKSPACE_SAVES_FILE_NAME, "");
        let bytes = encrypt_remote_blob(file, &key, &aad)?;
        write_atomic(&self.workspace_saves_path(), &bytes)
    }

    fn workspace_saves_path(&self) -> PathBuf {
        self.storage_root.join(WORKSPACE_SAVES_FILE_NAME)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::libs::workspace_save::tests::sample;
    use tempfile::tempdir;

    const PASSWORD: &str = "senha-mestra-longa";

    /// Long and distinctive on purpose. The test proves the id is not in the
    /// file in plaintext, and the id it used was `w1` -- two bytes, which
    /// random ciphertext hits by chance often enough to fail the test about
    /// once in four runs. A short needle cannot tell "not encrypted" from
    /// "unlucky".
    const SAVED_ID: &str = "workspace-save-id-that-ciphertext-will-not-contain";

    #[test]
    fn workspace_save_file_is_encrypted_local_and_survives_a_lock() {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        assert!(vault.workspace_saves().expect("empty").records.is_empty());

        let batches = |vault: &VaultManager| {
            let session = vault.begin_sync().expect("session");
            vault.pending_batches(&session).expect("batches").len()
        };
        let before = batches(&vault);
        let mut file = vault.workspace_saves().expect("read");
        file.upsert(&sample(SAVED_ID)).expect("upsert");
        vault.workspace_saves_write(&file).expect("write");
        vault.seed_mutations().expect("capture");
        assert_eq!(batches(&vault), before, "step 5a never enters the log");

        let raw = fs::read(dir.path().join("cofre").join(WORKSPACE_SAVES_FILE_NAME)).expect("file");
        let text = String::from_utf8_lossy(&raw);
        assert!(!text.contains("/srv/secret-folder") && !text.contains(SAVED_ID));

        vault.persist().expect("persist");
        vault.lock();
        assert!(vault.workspace_saves().is_err());
        vault.unlock(PASSWORD.into()).expect("open");
        assert!(vault
            .workspace_saves()
            .expect("read")
            .get(SAVED_ID)
            .is_some());
    }
}
