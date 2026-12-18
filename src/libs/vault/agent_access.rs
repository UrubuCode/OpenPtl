//! O que a IA pode usar, em `agent_access.bin`.
//!
//! É decisão deste aparelho e não entra no diário de sincronização: liberar um
//! servidor aqui não o libera nos outros.

use super::*;
use crate::constants::AGENT_ACCESS_FILE_NAME;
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

    /// Dispara quando este cofre tranca, por qualquer caminho: botão,
    /// inatividade, extensão, troca de cofre ou fim do aplicativo.
    pub fn lock_signal(&self) -> Result<CancelToken> {
        let session = self.runtime.session.as_ref();
        Ok(session.ok_or_else(|| anyhow!("Cofre trancado"))?.token())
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
        let mut access = vault.agent_access().expect("ler");
        assert!(!access.enabled && access.servers.is_empty());

        let batches = |vault: &VaultManager| {
            let session = vault.begin_sync().expect("sessao");
            vault.pending_batches(&session).expect("lotes").len()
        };
        let before = batches(&vault);
        access.enabled = true;
        access.servers.push(AgentServer {
            connection_id: "a".into(),
            mode: AgentMode::Free,
        });
        vault.agent_access_save(&access).expect("gravar");
        vault.seed_mutations().expect("capturar");
        assert_eq!(batches(&vault), before);

        vault.persist().expect("a limpeza não leva o arquivo");
        vault.lock();
        assert!(vault.agent_access().is_err() && vault.agent_access_save(&access).is_err());
        vault.unlock(PASSWORD.into()).expect("abrir");
        assert_eq!(vault.agent_access().expect("ler"), access);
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
        let signal = vault.lock_signal().expect("aberto");
        assert!(!signal.is_cancelled());
        vault.lock();
        assert!(signal.is_cancelled() && vault.lock_signal().is_err());
    }

    /// Bytes da versão 1: se quebrar, crie outro arquivo em vez de mudar a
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
        assert_eq!(encode_bin(&access).expect("codificar"), bytes);
        let read: AgentAccess = decode_bin(bytes, "v1").expect("ler");
        assert_eq!(read, access);
    }
}
