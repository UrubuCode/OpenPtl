use super::*;

impl VaultManager {
    /// Working known_hosts file materialized from the vault. Lives under the app
    /// data dir (no HOME dependency), so it works on Android. russh verifies host
    /// keys against this file; its content is mirrored into the encrypted vault.
    pub fn known_hosts_path(&self) -> PathBuf {
        self.known_hosts_path.clone()
    }

    pub(super) fn write_known_hosts_file(&self, content: &str) -> Result<()> {
        if let Some(parent) = self.known_hosts_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        write_atomic(&self.known_hosts_path, content.as_bytes()).with_context(|| {
            format!(
                "Falha ao escrever known_hosts em {}",
                self.known_hosts_path.display()
            )
        })
    }

    pub(super) fn read_known_hosts_store(&self) -> Result<String> {
        if !self.known_hosts_bin_path.exists() {
            return Ok(String::new());
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&self.known_hosts_bin_path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(KNOWN_HOSTS_FILE_NAME, ""),
            KNOWN_HOSTS_FILE_NAME,
        )
    }

    pub(super) fn write_known_hosts_store(&self, content: &str) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            &content.to_string(),
            &key,
            &self.aad_for(KNOWN_HOSTS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.known_hosts_bin_path, &encrypted)
    }

    /// Materializa o arquivo de trabalho a partir do `known_hosts.bin` do cofre.
    ///
    /// A leitura NÃO usa `unwrap_or_default`: uma falha de decifragem virava
    /// conteúdo vazio, e o `~/.ssh/known_hosts` do sistema era então importado
    /// por cima, apagando em silêncio os hosts confirmados no cofre.
    pub(super) fn apply_known_hosts_after_load(&mut self) -> Result<()> {
        let mut content = self.read_known_hosts_store()?;
        if content.trim().is_empty() {
            if let Some(legacy) = legacy_known_hosts_content() {
                content = legacy;
                self.write_known_hosts_store(&content)?;
            }
        }
        self.write_known_hosts_file(&content)
    }

    /// Recaptura para o cofre o que a sessão aprendeu ou revogou.
    pub fn capture_known_hosts(&mut self) -> Result<()> {
        self.assert_unlocked()?;
        let content = fs::read_to_string(&self.known_hosts_path).unwrap_or_default();
        let current = self.read_known_hosts_store()?;
        if content == current {
            return Ok(());
        }
        self.write_known_hosts_store(&content)?;
        self.capture_mutations()
    }

    /// Apaga o arquivo de trabalho em claro.
    ///
    /// Ele é o inventário completo de servidores — nomes, portas e chaves de
    /// host — e ficava no disco depois de trancar o cofre, à disposição de quem
    /// lesse o disco ou um backup. Chamado no `lock`.
    pub(super) fn discard_working_known_hosts(&self) -> Result<()> {
        match fs::remove_file(&self.known_hosts_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| {
                format!(
                    "Falha ao remover known_hosts de trabalho {}",
                    self.known_hosts_path.display()
                )
            }),
        }
    }
}
