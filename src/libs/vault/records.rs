use super::*;

impl VaultManager {
    /// Perfis para LISTAR: sem senha e sem chave privada.
    ///
    /// A regra do projeto diz que lista carrega resumo e que o conteúdo completo
    /// só sai do cofre para preencher um formulário de edição. O acessor
    /// devolvia tudo e confiava no mapeador para descartar: cada chamada criava
    /// uma cópia em claro de todo segredo do cofre, à toa. Quem edita usa
    /// `profile_by_id`, que é outro caminho.
    ///
    /// Isto NÃO altera o que vai para o disco: o `persist` lê do payload do
    /// runtime, não daqui.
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
            return Err(anyhow!("ID de host invalido: deve ser UUID"));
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

    /// Várias de uma vez, num lote só.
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
        self.persist()
    }

    pub fn profile_by_id(&self, id: &str) -> Result<ConnectionProfile> {
        let mut profile = self
            .payload()?
            .connections
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("Perfil {} nao encontrado", id))?;
        profile.normalize_protocols();
        Ok(profile)
    }

    pub fn keychain_by_id(&self, id: &str) -> Result<KeychainEntry> {
        self.payload()?
            .keychain
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or_else(|| anyhow!("Keychain {} nao encontrado", id))
    }

    /// Credenciais para LISTAR: sem senha e sem chave privada.
    ///
    /// Mesma razão de `connections_list`. Quem edita usa `keychain_by_id`.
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
            return Err(anyhow!("ID de keychain invalido: deve ser UUID"));
        }

        entry.name = entry.name.trim().to_string();
        entry.password = normalize_secret(entry.password.take());
        entry.private_key = normalize_secret(entry.private_key.take());
        entry.public_key = normalize_option(entry.public_key);
        entry.passphrase = normalize_option(entry.passphrase);

        if entry.name.is_empty() {
            return Err(anyhow!("Nome e obrigatorio no keychain"));
        }

        if entry.private_key.is_none() && entry.public_key.is_none() && entry.password.is_none() {
            return Err(anyhow!(
                "Informe ao menos uma credencial no keychain (senha, chave privada ou chave publica)"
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
            return Err(anyhow!("Label e obrigatorio"));
        }
        if server.address.is_empty() {
            return Err(anyhow!("Endereco e obrigatorio"));
        }
        if !server.address.starts_with("http://") && !server.address.starts_with("https://") {
            return Err(anyhow!("Endereco deve comecar com http:// ou https://"));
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
            return Err(anyhow!("Nao e possivel remover o servidor padrao"));
        }
        let is_remote = self
            .payload()?
            .auth_servers
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.from_remote)
            .unwrap_or(false);
        if is_remote {
            return Err(anyhow!("Nao e possivel remover servidor remoto"));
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
            .ok_or_else(|| anyhow!("Servidor de auth nao encontrado"))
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
