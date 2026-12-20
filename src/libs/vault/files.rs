use super::*;

impl VaultManager {
    /// Master key in the clear. It only exists while the vault is unlocked.
    pub(crate) fn current_master(&self) -> Result<Zeroizing<[u8; 32]>> {
        self.runtime
            .master
            .clone()
            .ok_or_else(|| anyhow!("Vault key unavailable"))
    }

    /// Subkey of the local `.bin` files.
    pub(crate) fn local_file_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        Ok(subkey(&*self.current_master()?, KeyDomain::LocalFile))
    }

    /// Subkey of the local journal (`mutations.bin`).
    pub(crate) fn journal_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        Ok(subkey(&*self.current_master()?, KeyDomain::Journal))
    }

    /// Subkey of the batches and snapshots published on Drive.
    pub fn remote_object_key(&self) -> Result<Zeroizing<[u8; 32]>> {
        Ok(subkey(&*self.current_master()?, KeyDomain::RemoteObject))
    }

    /// AAD of a file of this vault.
    pub(crate) fn aad_for(&self, kind: &str, record_id: &str) -> Vec<u8> {
        file_aad(&self.vault_id(), kind, record_id)
    }

    pub fn decrypt_manifest_bytes(&self, encrypted_bytes: &[u8]) -> Result<ManifestBinPayload> {
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = decode_bin(encrypted_bytes, "manifest.bin is invalid")?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(MANIFEST_FILE_NAME, ""),
            "manifest.bin",
        )
    }

    pub fn read_local_bin_file(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let normalized = normalize_bin_file_name(name)?;
        let path = self.storage_root.join(&normalized);
        if !path.exists() {
            return Ok(None);
        }
        let bytes =
            fs::read(&path).with_context(|| format!("Failed to read file {}", path.display()))?;
        Ok(Some(bytes))
    }

    pub fn write_local_bin_file(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let normalized = normalize_bin_file_name(name)?;
        let path = self.storage_root.join(&normalized);
        write_atomic(&path, bytes)
    }

    pub fn remove_local_bin_file(&self, name: &str) -> Result<()> {
        let normalized = normalize_bin_file_name(name)?;
        let path = self.storage_root.join(&normalized);
        if path.exists() {
            fs::remove_file(&path)
                .with_context(|| format!("Failed to remove file {}", path.display()))?;
        }
        Ok(())
    }

    pub fn list_local_bin_files(&self) -> Result<Vec<(String, Vec<u8>)>> {
        if !self.storage_root.exists() {
            return Ok(Vec::new());
        }

        let entries = fs::read_dir(&self.storage_root)
            .with_context(|| format!("Failed to list {}", self.storage_root.display()))?;
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
            else {
                continue;
            };
            if !is_bin_file_name(&name) {
                continue;
            }
            let bytes = fs::read(&path)
                .with_context(|| format!("Failed to read file {}", path.display()))?;
            files.push((name, bytes));
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(files)
    }

    pub fn replace_local_files(&mut self, files: &HashMap<String, Vec<u8>>) -> Result<()> {
        self.clear_local_storage()?;
        fs::create_dir_all(&self.storage_root)
            .with_context(|| format!("Failed to create {}", self.storage_root.display()))?;

        for (name, bytes) in files {
            let normalized = normalize_bin_file_name(name)?;
            let path = self.storage_root.join(&normalized);
            write_atomic(&path, bytes)?;
        }

        if self.runtime.unlocked {
            self.reload_unlocked_from_disk()?;
        }

        Ok(())
    }

    pub fn clear_local_storage(&self) -> Result<()> {
        if !self.storage_root.exists() {
            return Ok(());
        }

        let entries = fs::read_dir(&self.storage_root)
            .with_context(|| format!("Failed to list {}", self.storage_root.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path)
                    .with_context(|| format!("Failed to remove folder {}", path.display()))?;
            } else {
                fs::remove_file(&path)
                    .with_context(|| format!("Failed to remove file {}", path.display()))?;
            }
        }
        Ok(())
    }

    /// Checks the password against an `openptl.bin` coming from the backup, without opening the
    /// vault. Unwrapping the master key IS the verification.
    pub fn validate_password_for_openptl_bytes(
        &self,
        openptl_bytes: &[u8],
        password: &str,
    ) -> Result<bool> {
        let header: OpenPtlBin = decode_bin(openptl_bytes, "openptl.bin is invalid")?;
        let wrapping = derive_wrapping_key(password.trim(), &header.kdf)?;
        Ok(unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )
        .is_ok())
    }

    pub fn local_manifest_snapshot(&self) -> Result<ManifestBinPayload> {
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&self.manifest_path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(MANIFEST_FILE_NAME, ""),
            "manifest.bin",
        )
    }

    pub fn reload_unlocked_from_disk_and_persist(&mut self) -> Result<()> {
        self.reload_unlocked_from_disk()?;
        self.persist()
    }

    pub fn save_window_state(&mut self, next: WindowState) -> Result<()> {
        self.assert_unlocked()?;
        let payload = self.payload_mut()?;
        payload.window_state = Some(next);
        self.persist()
    }

    pub fn window_state(&self) -> Result<Option<WindowState>> {
        Ok(self.payload()?.window_state.clone())
    }
}
