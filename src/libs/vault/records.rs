use super::*;

impl VaultManager {
    /// Profiles to LIST: without password and without private key.
    ///
    /// The project rule says a list carries a summary and the full content
    /// only leaves the vault to fill an edit form. The accessor
    /// returned everything and trusted the mapper to discard: every call created
    /// a clear copy of every secret in the vault, for nothing. Whoever edits uses
    /// `profile_by_id`, which is another path.
    ///
    /// This does NOT change what goes to disk: `persist` reads from the runtime
    /// payload, not from here.
    pub fn connections_list(&self) -> Result<Vec<ConnectionProfile>> {
        let mut connections = self.payload()?.connections.clone();
        for profile in &mut connections {
            profile.normalize_protocols();
            profile.password = None;
            profile.private_key = None;
        }
        Ok(connections)
    }

    pub fn connection_save(&mut self, mut profile: ConnectionProfile) -> Result<ConnectionProfile> {
        self.assert_unlocked()?;

        if profile.id.trim().is_empty() {
            profile.id = uuid::Uuid::new_v4().to_string();
        }

        if uuid::Uuid::parse_str(profile.id.trim()).is_err() {
            return Err(anyhow!("Invalid host ID: must be a UUID"));
        }

        if profile.port == 0 {
            profile.port = 22;
        }

        profile.host = profile.host.trim().to_string();
        profile.username = profile.username.trim().to_string();
        if profile.name.trim().is_empty() {
            profile.name = profile.host.clone();
        } else {
            profile.name = profile.name.trim().to_string();
        }

        profile.password = normalize_secret(profile.password.take());
        profile.private_key = normalize_secret(profile.private_key.take());
        profile.keychain_id = normalize_option(profile.keychain_id);
        profile.remote_path = normalize_option(profile.remote_path);
        profile.normalize_protocols();

        let payload = self.payload_mut()?;
        payload.connections.retain(|item| item.id != profile.id);
        payload.connections.push(profile.clone());
        payload.connections.sort_by(|a, b| a.name.cmp(&b.name));
        touch_local_change(payload);

        self.persist()?;
        Ok(profile)
    }

    pub fn connection_delete(&mut self, id: &str) -> Result<()> {
        self.connections_delete(&[id.to_string()])
    }

    /// Several at once, in a single batch.
    pub fn connections_delete(&mut self, ids: &[String]) -> Result<()> {
        self.assert_unlocked()?;
        let payload = self.payload_mut()?;
        payload.connections.retain(|item| !ids.contains(&item.id));
        touch_local_change(payload);
        let mut folders = self.read_groups_store()?;
        if folders.places.iter().any(|place| ids.contains(&place.id)) {
            folders.places.retain(|place| !ids.contains(&place.id));
            self.write_groups_store(&folders)?;
        }

        // Settings left behind would keep syncing with nothing to belong to,
        // and would reattach themselves to whatever reused the id.
        let mut options = self.read_connection_options_store()?;
        if options.options.iter().any(|held| ids.contains(&held.id)) {
            options.options.retain(|held| !ids.contains(&held.id));
            self.write_connection_options_store(&options)?;
        }

        self.persist()
    }

    pub fn profile_by_id(&self, id: &str) -> Result<ConnectionProfile> {
        let mut profile = self
            .payload()?
            .connections
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("Profile {} not found", id))?;
        profile.normalize_protocols();
        Ok(profile)
    }

    pub fn keychain_by_id(&self, id: &str) -> Result<KeychainEntry> {
        self.payload()?
            .keychain
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("Keychain {} not found", id))
    }

    /// Credentials to LIST: without password and without private key.
    ///
    /// Same reason as `connections_list`. Whoever edits uses `keychain_by_id`.
    pub fn keychain_list(&self) -> Result<Vec<KeychainEntry>> {
        let mut entries = self.payload()?.keychain.clone();
        for entry in &mut entries {
            entry.password = None;
            entry.private_key = None;
        }
        Ok(entries)
    }

    pub fn keychain_save(&mut self, mut entry: KeychainEntry) -> Result<KeychainEntry> {
        self.assert_unlocked()?;

        if entry.id.trim().is_empty() {
            entry.id = uuid::Uuid::new_v4().to_string();
            entry.created_at = Utc::now().timestamp();
        }

        if uuid::Uuid::parse_str(entry.id.trim()).is_err() {
            return Err(anyhow!("Invalid keychain ID: must be a UUID"));
        }

        entry.name = entry.name.trim().to_string();
        entry.password = normalize_secret(entry.password.take());
        entry.private_key = normalize_secret(entry.private_key.take());
        entry.public_key = normalize_option(entry.public_key);
        entry.passphrase = normalize_option(entry.passphrase);

        if entry.name.is_empty() {
            return Err(anyhow!("Name is required in the keychain"));
        }

        if entry.private_key.is_none() && entry.public_key.is_none() && entry.password.is_none() {
            return Err(anyhow!(
                "Enter at least one credential in the keychain (password, private key or public key)"
            ));
        }

        let payload = self.payload_mut()?;
        payload.keychain.retain(|item| item.id != entry.id);
        payload.keychain.push(entry.clone());
        payload.keychain.sort_by(|a, b| a.name.cmp(&b.name));
        touch_local_change(payload);
        self.persist()?;

        Ok(entry)
    }

    pub fn keychain_delete(&mut self, id: &str) -> Result<()> {
        self.assert_unlocked()?;
        let payload = self.payload_mut()?;
        payload.keychain.retain(|item| item.id != id);
        touch_local_change(payload);
        self.persist()
    }

    pub fn auth_servers_list(&self) -> Result<Vec<AuthServer>> {
        let mut servers = if self.runtime.unlocked {
            self.payload()?.auth_servers.clone()
        } else {
            Vec::new()
        };
        ensure_default_server(&mut servers);
        servers.sort_by(|a, b| a.label.cmp(&b.label));
        Ok(servers)
    }

    pub fn merge_remote_servers(&mut self, remote: Vec<AuthServer>) -> Result<()> {
        if !self.runtime.unlocked {
            return Ok(());
        }

        let payload = self.payload_mut()?;
        for mut server in remote {
            server.from_remote = true;
            if let Some(existing) = payload.auth_servers.iter_mut().find(|s| s.id == server.id) {
                *existing = server;
            } else {
                payload.auth_servers.push(server);
            }
        }
        ensure_default_server(&mut payload.auth_servers);
        self.persist()
    }

    pub fn auth_server_save(&mut self, mut server: AuthServer) -> Result<AuthServer> {
        self.assert_unlocked()?;

        if server.id.trim().is_empty() {
            server.id = uuid::Uuid::new_v4().to_string();
        }

        server.label = server.label.trim().to_string();
        server.address = server.address.trim().trim_end_matches('/').to_string();

        if server.label.is_empty() {
            return Err(anyhow!("Label is required"));
        }
        if server.address.is_empty() {
            return Err(anyhow!("Address is required"));
        }
        if !server.address.starts_with("http://") && !server.address.starts_with("https://") {
            return Err(anyhow!("Address must start with http:// or https://"));
        }

        let payload = self.payload_mut()?;
        payload.auth_servers.retain(|s| s.id != server.id);
        payload.auth_servers.push(server.clone());
        ensure_default_server(&mut payload.auth_servers);
        payload.auth_servers.sort_by(|a, b| a.label.cmp(&b.label));
        touch_local_change(payload);
        self.persist()?;

        Ok(server)
    }

    pub fn auth_server_delete(&mut self, id: &str) -> Result<()> {
        self.assert_unlocked()?;
        if id == "default" {
            return Err(anyhow!("The default server cannot be removed"));
        }
        let is_remote = self
            .payload()?
            .auth_servers
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.from_remote)
            .unwrap_or(false);
        if is_remote {
            return Err(anyhow!("A remote server cannot be removed"));
        }
        let payload = self.payload_mut()?;
        payload.auth_servers.retain(|s| s.id != id);
        if payload.settings.selected_auth_server_id.as_deref() == Some(id) {
            payload.settings.selected_auth_server_id = None;
        }
        ensure_default_server(&mut payload.auth_servers);
        touch_local_change(payload);
        self.persist()
    }

    pub fn selected_auth_server(&self) -> Result<AuthServer> {
        if !self.runtime.unlocked {
            return Ok(AuthServer::default_server());
        }

        let payload = self.payload()?;
        let selected_id = payload
            .settings
            .selected_auth_server_id
            .as_deref()
            .unwrap_or("default");
        payload
            .auth_servers
            .iter()
            .find(|s| s.id == selected_id)
            .cloned()
            .or_else(|| Some(AuthServer::default_server()))
            .ok_or_else(|| anyhow!("Auth server not found"))
    }

    pub fn settings_get(&self) -> Result<AppSettings> {
        Ok(self.payload()?.settings.clone())
    }

    pub fn settings_update(&mut self, mut settings: AppSettings) -> Result<AppSettings> {
        self.assert_unlocked()?;
        settings.external_editor_command = settings.external_editor_command.trim().to_string();
        settings.known_hosts_path = settings.known_hosts_path.trim().to_string();
        settings.sync_interval_minutes = settings.sync_interval_minutes.clamp(1, 60);
        settings.sftp_chunk_size_kb = settings.sftp_chunk_size_kb.clamp(64, 8192);
        settings.sftp_reconnect_delay_seconds = settings.sftp_reconnect_delay_seconds.clamp(1, 120);
        settings.inactivity_lock_minutes = settings.inactivity_lock_minutes.clamp(1, 240);
        settings.reconnect_delay_seconds = settings.reconnect_delay_seconds.clamp(1, 120);

        let payload = self.payload_mut()?;
        payload.settings = settings.clone();
        touch_local_change(payload);
        self.persist()?;

        Ok(settings)
    }

    pub fn sync_metadata(&self) -> Result<SyncMetadata> {
        Ok(self.payload()?.sync.clone())
    }

    pub fn set_sync_metadata(&mut self, metadata: SyncMetadata) -> Result<()> {
        let payload = self.payload_mut()?;
        payload.sync = metadata;
        self.persist()
    }
}
