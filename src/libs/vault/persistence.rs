use super::*;

impl VaultManager {
    pub(super) fn reload_unlocked_from_disk(&mut self) -> Result<()> {
        self.assert_unlocked()?;

        let header = self.read_openptl_file()?;

        // The master key on disk has to be the same one that is open: if the
        // header belongs to another vault, reloading would mix contexts.
        let master = self.current_master()?;
        let mut payload = self.read_payload_from_disk()?;
        payload.version = CURRENT_PAYLOAD_VERSION;
        ensure_default_server(&mut payload.auth_servers);
        drop(master);

        self.runtime.payload = Some(payload);
        self.runtime.kdf = Some(header.kdf.clone());
        self.runtime.created_at = Some(header.created_at);

        self.apply_known_hosts_after_load()?;
        Ok(())
    }

    pub(super) fn assert_unlocked(&self) -> Result<()> {
        if !self.runtime.unlocked {
            return Err(anyhow!("Vault is locked. Unlock it to continue."));
        }
        Ok(())
    }

    pub(super) fn payload(&self) -> Result<&VaultPayload> {
        self.assert_unlocked()?;
        self.runtime
            .payload
            .as_ref()
            .ok_or_else(|| anyhow!("Vault payload unavailable"))
    }

    pub(super) fn payload_mut(&mut self) -> Result<&mut VaultPayload> {
        self.assert_unlocked()?;
        self.runtime
            .payload
            .as_mut()
            .ok_or_else(|| anyhow!("Vault payload unavailable"))
    }

    pub(super) fn persist(&mut self) -> Result<()> {
        self.assert_unlocked()?;

        let key = self.local_file_key()?;
        // Captured before the mutable borrow of the payload: the AAD needs the vault
        // id inside the loops.
        let vault_id = self.vault_id();

        fs::create_dir_all(&self.storage_root)
            .with_context(|| format!("Failed to create {}", self.storage_root.display()))?;

        let now = Utc::now().timestamp();
        let created_at = self.runtime.created_at.unwrap_or(now);

        let payload = self
            .runtime
            .payload
            .as_mut()
            .ok_or_else(|| anyhow!("Vault payload unavailable"))?;

        for profile in &mut payload.connections {
            if profile.id.trim().is_empty() {
                profile.id = uuid::Uuid::new_v4().to_string();
            }
            ensure_uuid(&profile.id, "host")?;
            profile.normalize_protocols();
        }

        for entry in &mut payload.keychain {
            if entry.id.trim().is_empty() {
                entry.id = uuid::Uuid::new_v4().to_string();
                entry.created_at = now;
            }
            ensure_uuid(&entry.id, "keychain")?;
        }

        payload.connections.sort_by(|a, b| a.name.cmp(&b.name));
        payload.keychain.sort_by(|a, b| a.name.cmp(&b.name));
        ensure_default_server(&mut payload.auth_servers);

        let profile_payload = ProfileBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            settings: payload.settings.clone(),
            sync: payload.sync.clone(),
            auth_servers: payload.auth_servers.clone(),
            window_state: payload.window_state.clone(),
        };

        let mut hosts = BTreeSet::new();
        let mut keychain = BTreeSet::new();
        let mut expected_files = HashSet::new();

        for profile in &payload.connections {
            let file_name = format!("{}.bin", profile.id);
            let path = self.storage_root.join(&file_name);
            let encrypted = encrypt_bin_payload(
                profile,
                &key,
                &file_aad(&vault_id, "host", &profile.id),
                now,
            )?;
            let encoded = encode_bin(&encrypted)?;
            write_atomic(&path, &encoded)?;
            hosts.insert(profile.id.clone());
            expected_files.insert(file_name);
        }

        for entry in &payload.keychain {
            let file_name = format!("{}.bin", entry.id);
            let path = self.storage_root.join(&file_name);
            let encrypted = encrypt_bin_payload(
                entry,
                &key,
                &file_aad(&vault_id, "keychain", &entry.id),
                now,
            )?;
            let encoded = encode_bin(&encrypted)?;
            write_atomic(&path, &encoded)?;
            keychain.insert(entry.id.clone());
            expected_files.insert(file_name);
        }

        let manifest_payload = ManifestBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            hosts,
            keychain,
        };
        let manifest_encrypted = encrypt_bin_payload(
            &manifest_payload,
            &key,
            &file_aad(&vault_id, MANIFEST_FILE_NAME, ""),
            now,
        )?;
        write_bin_file(&self.manifest_path, &manifest_encrypted)?;

        let profile_encrypted = encrypt_bin_payload(
            &profile_payload,
            &key,
            &file_aad(&vault_id, PROFILE_FILE_NAME, ""),
            now,
        )?;
        write_bin_file(&self.profile_path, &profile_encrypted)?;

        // The header is NOT rewritten here. It holds the wrapped master key,
        // which `persist` does not change; only `init` and the password change touch it.
        // Rewriting it on every save is what left the vault with a new
        // header and data encrypted by the old key.

        self.runtime.created_at = Some(created_at);
        self.cleanup_stale_item_files(&expected_files)?;
        // The log is fed after the vault has been written: a batch can only
        // describe a state that has already survived to disk.
        self.capture_mutations()
    }

    /// Remove the item files whose record is gone.
    ///
    /// **Only files named after a UUID.** `expected` holds exactly
    /// `<id>.bin` for each connection and keychain entry, so those are
    /// the only files this is entitled to judge; every other `.bin` in
    /// the directory is a named domain file belonging to somebody else,
    /// which `persist` knows nothing about.
    ///
    /// This used to be the other way round -- delete everything absent
    /// from a hand-kept list of names -- and the inversion is the whole
    /// point. Such a list can only be correct for the files that
    /// existed when it was last edited. `ledger.bin` was lost that way
    /// and the list grew a line; `apps.bin` and
    /// `connection_options.bin` were still missing from it, so every
    /// save unregistered every application, and worse, the next
    /// `capture_mutations` read the vanished settings as "none" and
    /// told every other device to delete them. A rule that has to be
    /// remembered is a rule that gets forgotten. This one cannot be:
    /// a new domain file simply is not a UUID.
    pub(super) fn cleanup_stale_item_files(&self, expected: &HashSet<String>) -> Result<()> {
        let entries = fs::read_dir(&self.storage_root)
            .with_context(|| format!("Failed to list {}", self.storage_root.display()))?;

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

            if !is_bin_file_name(&name) || expected.contains(&name) {
                continue;
            }
            // The gate that replaced the list of names. A domain file is
            // called what it holds; only an item file is called by its
            // record's id, and only an item file may be deleted here.
            let stem = name.trim_end_matches(".bin").trim_end_matches(".BIN");
            if uuid::Uuid::parse_str(stem).is_err() {
                continue;
            }

            fs::remove_file(&path)
                .with_context(|| format!("Failed to remove stale file {}", path.display()))?;
        }

        Ok(())
    }

    pub(super) fn read_openptl_file(&self) -> Result<OpenPtlBin> {
        read_bin_file(&self.openptl_path)
    }

    pub(super) fn read_payload_from_disk(&self) -> Result<VaultPayload> {
        let key = self.local_file_key()?;
        let profile_encrypted: EncryptedBin = read_bin_file(&self.profile_path)?;
        let profile_payload: ProfileBinPayload = decrypt_bin_payload(
            &profile_encrypted,
            &key,
            &self.aad_for(PROFILE_FILE_NAME, ""),
            PROFILE_FILE_NAME,
        )?;

        let manifest_encrypted: EncryptedBin = read_bin_file(&self.manifest_path)?;
        let manifest_payload: ManifestBinPayload = decrypt_bin_payload(
            &manifest_encrypted,
            &key,
            &self.aad_for(MANIFEST_FILE_NAME, ""),
            MANIFEST_FILE_NAME,
        )?;

        if profile_payload.version != CURRENT_PAYLOAD_VERSION {
            return Err(anyhow!(
                "Unsupported profile.bin version. Current: {}, found: {}",
                CURRENT_PAYLOAD_VERSION,
                profile_payload.version
            ));
        }

        if manifest_payload.version != CURRENT_PAYLOAD_VERSION {
            return Err(anyhow!(
                "Unsupported manifest.bin version. Current: {}, found: {}",
                CURRENT_PAYLOAD_VERSION,
                manifest_payload.version
            ));
        }

        let mut connections = Vec::new();
        let mut keychain = Vec::new();

        for uuid in manifest_payload.hosts {
            ensure_uuid(&uuid, "host")?;
            let path = self.storage_root.join(format!("{}.bin", uuid));
            let encoded = fs::read(&path)
                .with_context(|| format!("Failed to read file {}", path.display()))?;
            let encrypted: EncryptedBin = decode_bin(&encoded, "Host file is invalid")?;
            let mut profile: ConnectionProfile =
                decrypt_bin_payload(&encrypted, &key, &self.aad_for("host", &uuid), "Host file")?;
            profile.id = uuid;
            profile.normalize_protocols();
            connections.push(profile);
        }

        for uuid in manifest_payload.keychain {
            ensure_uuid(&uuid, "keychain")?;
            let path = self.storage_root.join(format!("{}.bin", uuid));
            let encoded = fs::read(&path)
                .with_context(|| format!("Failed to read file {}", path.display()))?;
            let encrypted: EncryptedBin = decode_bin(&encoded, "Keychain file is invalid")?;
            // The AAD carries the id: a file moved from another record does not
            // decrypt, instead of being accepted and relabelled.
            let mut entry: KeychainEntry = decrypt_bin_payload(
                &encrypted,
                &key,
                &self.aad_for("keychain", &uuid),
                "Keychain file",
            )?;
            entry.id = uuid;
            keychain.push(entry);
        }

        Ok(VaultPayload {
            version: CURRENT_PAYLOAD_VERSION,
            connections,
            keychain,
            settings: profile_payload.settings,
            sync: profile_payload.sync,
            auth_servers: profile_payload.auth_servers,
            window_state: profile_payload.window_state,
        })
    }

    pub(super) fn vault_initialized(&self) -> bool {
        self.openptl_exists() && self.profile_path.exists() && self.manifest_path.exists()
    }

    pub(super) fn openptl_exists(&self) -> bool {
        self.openptl_path.exists()
    }
}
