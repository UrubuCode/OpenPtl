//! Extensões de navegador autorizadas, em `browser_pairings.bin`.
//!
//! Fica dentro do cofre para ninguém acrescentar uma sem abri-lo. É estado
//! deste aparelho e não entra no diário de sincronização.

use super::*;
use crate::constants::BROWSER_PAIRINGS_FILE_NAME;

/// O formato em disco é posicional: campo novo vai para outro arquivo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserPairing {
    /// Chave pública da extensão, sem compressão.
    pub key: Vec<u8>,
    pub browser: String,
    pub created_at: i64,
}

impl VaultManager {
    fn browser_pairings_path(&self) -> PathBuf {
        self.storage_root.join(BROWSER_PAIRINGS_FILE_NAME)
    }

    pub fn browser_pairings(&self) -> Result<Vec<BrowserPairing>> {
        self.assert_unlocked()?;
        let path = self.browser_pairings_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(BROWSER_PAIRINGS_FILE_NAME, ""),
            BROWSER_PAIRINGS_FILE_NAME,
        )
    }

    pub fn browser_is_paired(&self, key: &[u8]) -> Result<bool> {
        let pairings = self.browser_pairings()?;
        Ok(pairings.iter().any(|pairing| pairing.key == key))
    }

    pub fn browser_pair(&mut self, key: &[u8], browser: &str) -> Result<()> {
        let mut pairings = self.browser_pairings()?;
        pairings.retain(|pairing| pairing.key != key);
        pairings.push(BrowserPairing {
            key: key.to_vec(),
            browser: browser.to_string(),
            created_at: Utc::now().timestamp(),
        });
        self.write_browser_pairings(&pairings)
    }

    pub fn browser_unpair(&mut self, key: &[u8]) -> Result<()> {
        let mut pairings = self.browser_pairings()?;
        pairings.retain(|pairing| pairing.key != key);
        self.write_browser_pairings(&pairings)
    }

    fn write_browser_pairings(&self, pairings: &Vec<BrowserPairing>) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            pairings,
            &key,
            &self.aad_for(BROWSER_PAIRINGS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.browser_pairings_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use tempfile::tempdir;

    #[test]
    fn a_pairing_survives_cleanup_and_only_opens_with_the_vault() {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init("senha-mestra-longa".into()).expect("init");
        vault.browser_pair(&[4; 65], "Firefox").expect("parear");
        vault.browser_pair(&[4; 65], "Firefox").expect("de novo");
        vault.persist().expect("persist");
        assert_eq!(vault.browser_pairings().expect("lista").len(), 1);
        assert!(vault.browser_is_paired(&[4; 65]).expect("consulta"));
        assert!(!vault.browser_is_paired(&[5; 65]).expect("consulta"));

        vault.lock();
        assert!(vault.browser_is_paired(&[4; 65]).is_err());
        assert!(vault.browser_pair(&[5; 65], "Outro").is_err());

        vault.unlock("senha-mestra-longa".into()).expect("abrir");
        vault.browser_unpair(&[4; 65]).expect("remover");
        assert!(!vault.browser_is_paired(&[4; 65]).expect("consulta"));
    }
}
