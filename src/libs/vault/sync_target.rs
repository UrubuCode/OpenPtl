//! Destino de sincronização do cofre, em `sync_target.bin`.
//!
//! Cada cofre escolhe um destino. A escolha é deste aparelho e não viaja pelo
//! log: outro aparelho pode entrar no mesmo cofre por outro caminho, e o
//! nome do repositório não é dado do cofre.

use super::*;
use crate::constants::SYNC_TARGET_FILE_NAME;
use crate::libs::models::{SyncTarget, SyncTargetBinPayload};

impl VaultManager {
    fn sync_target_path(&self) -> PathBuf {
        self.storage_root.join(SYNC_TARGET_FILE_NAME)
    }

    /// Destino escolhido. Sem arquivo vale o Drive, que é o que todo cofre
    /// anterior a esta escolha já usava.
    pub fn sync_target(&self) -> Result<SyncTarget> {
        Ok(self.read_sync_target()?.target)
    }

    /// Diz se o destino atual ainda espera o estado completo deste aparelho.
    pub fn sync_needs_seed(&self) -> Result<bool> {
        Ok(self.read_sync_target()?.needs_seed)
    }

    /// Troca o destino. Trocar de verdade marca a semeadura: o destino novo
    /// não tem nada do que já foi confirmado no anterior.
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

    /// O destino recebeu o estado completo.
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
