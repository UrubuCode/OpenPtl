//! What the AI may use, in `agent_access.bin`.
//!
//! It is this device's decision and does not enter the synchronization journal: releasing a
//! server here does not release it on the others.

use super::*;
use crate::constants::{AGENT_ACCESS_FILE_NAME, AGENT_MANAGE_FILE_NAME};
use crate::libs::models::AgentAccess;

impl VaultManager {
    pub fn agent_access(&self) -> Result<AgentAccess> {
        self.assert_unlocked()?;
        let path = self.agent_access_path();
        if !path.exists() {
            return Ok(AgentAccess {
                version: CURRENT_PAYLOAD_VERSION,
                ..AgentAccess::default()
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(AGENT_ACCESS_FILE_NAME, ""),
            AGENT_ACCESS_FILE_NAME,
        )
    }

    pub fn agent_access_save(&mut self, access: &AgentAccess) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            access,
            &key,
            &self.aad_for(AGENT_ACCESS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.agent_access_path(), &encrypted)
    }

    /// May the AI organize the connections? It stays outside `AgentAccess`, whose
    /// format is positional.
    pub fn agent_manage(&self) -> Result<bool> {
        self.assert_unlocked()?;
        let path = self.storage_root.join(AGENT_MANAGE_FILE_NAME);
        if !path.exists() {
            return Ok(false);
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        let aad = self.aad_for(AGENT_MANAGE_FILE_NAME, "");
        decrypt_bin_payload(&encrypted, &key, &aad, AGENT_MANAGE_FILE_NAME)
    }

    pub fn agent_manage_save(&mut self, allowed: bool) -> Result<()> {
        let key = self.local_file_key()?;
        let aad = self.aad_for(AGENT_MANAGE_FILE_NAME, "");
        let encrypted = encrypt_bin_payload(&allowed, &key, &aad, Utc::now().timestamp())?;
        write_bin_file(&self.storage_root.join(AGENT_MANAGE_FILE_NAME), &encrypted)
    }

    /// Fires when this vault locks, by any path: button,
    /// inactivity, extension, vault switch or application exit.
    pub fn lock_signal(&self) -> Result<CancelToken> {
        let open = self.runtime.open.as_ref();
        Ok(open.ok_or_else(|| anyhow!("Vault is locked"))?.token())
    }

    fn agent_access_path(&self) -> PathBuf {
        self.storage_root.join(AGENT_ACCESS_FILE_NAME)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::libs::models::{AgentMode, AgentServer};
    use tempfile::tempdir;

    const PASSWORD: &str = "senha-mestra-longa";

    #[test]
    fn access_starts_off_survives_locking_and_never_syncs() {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        let mut access = vault.agent_access().expect("read");
        assert!(!access.enabled && access.servers.is_empty());

        let batches = |vault: &VaultManager| {
            let session = vault.begin_sync().expect("session");
            vault.pending_batches(&session).expect("batches").len()
        };
        let before = batches(&vault);
        access.enabled = true;
        access.servers.push(AgentServer {
            connection_id: "a".into(),
            mode: AgentMode::Free,
        });
        vault.agent_access_save(&access).expect("write");
        assert!(!vault.agent_manage().expect("read"), "starts switched off");
        vault.agent_manage_save(true).expect("write");
        vault.seed_mutations().expect("capture");
        assert_eq!(batches(&vault), before);

        vault.persist().expect("the cleanup does not take the file");
        vault.lock();
        assert!(vault.agent_access().is_err() && vault.agent_access_save(&access).is_err());
        vault.unlock(PASSWORD.into()).expect("open");
        assert_eq!(vault.agent_access().expect("read"), access);
        assert!(vault.agent_manage().expect("read"));
        assert_eq!(access.mode_of("a"), Some(AgentMode::Free));
        assert_eq!(access.mode_of("b"), None);
        access.enabled = false;
        assert_eq!(access.mode_of("a"), None);
    }

    #[test]
    fn locking_fires_the_signal() {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        let signal = vault.lock_signal().expect("open");
        assert!(!signal.is_cancelled());
        vault.lock();
        assert!(signal.is_cancelled() && vault.lock_signal().is_err());
    }

    /// Bytes of version 1: if it breaks, create another file instead of changing the
    /// struct.
    #[test]
    fn the_first_format_keeps_opening() {
        let server = |id: &str, mode| AgentServer {
            connection_id: id.into(),
            mode,
        };
        let access = AgentAccess {
            version: 1,
            enabled: true,
            servers: vec![server("a", AgentMode::Ask), server("b", AgentMode::Free)],
        };
        let bytes = b"\x01\x01\x02\x01a\x00\x01b\x01";
        assert_eq!(encode_bin(&access).expect("encode"), bytes);
        let read: AgentAccess = decode_bin(bytes, "v1").expect("read");
        assert_eq!(read, access);
    }
}
