//! Ciclo de vida do cofre: criar, abrir, trancar e trocar a senha mestre.
//!
//! A senha nunca cifra dado. Ela deriva, via Argon2id, uma chave que só
//! desembrulha a chave mestra aleatória guardada no cabeçalho — e é essa chave
//! mestra que, por HKDF, gera as subchaves de cada domínio.
//!
//! Essa indireção é o que torna trocar a senha uma operação de 32 bytes no
//! cabeçalho. Na versão anterior a senha cifrava tudo diretamente, trocar a
//! senha exigia recifrar o cofre inteiro, e recifrar pela metade era o que
//! corrompia notas, diário e sincronização.

use super::*;

/// Mínimo da senha mestre.
///
/// O cabeçalho remoto dá a quem tem a pasta do Drive um alvo para dicionário
/// offline. O Argon2id encarece cada tentativa, mas não salva uma senha curta.
/// O piso e de produto: 8 caracteres. A 532 ms por tentativa um dicionario
/// fica caro, mas senha curta continua sendo o elo fraco deste modelo.
pub const MIN_MASTER_PASSWORD: usize = 8;

impl VaultManager {
    pub fn init(&mut self, password: String) -> Result<VaultStatus> {
        let password = Zeroizing::new(password);
        if self.vault_initialized() {
            return Err(anyhow!("Vault ja foi inicializado"));
        }

        let pass = normalized_password(&password)?;
        self.clear_local_storage()?;

        let kdf = KdfParams::recommended(random_salt());
        let master = random_master_key();

        let mut payload = VaultPayload {
            version: CURRENT_PAYLOAD_VERSION,
            ..VaultPayload::default()
        };
        ensure_default_server(&mut payload.auth_servers);

        self.runtime = VaultRuntime {
            unlocked: true,
            master: Some(master),
            kdf: Some(kdf.clone()),
            payload: Some(payload),
            created_at: Some(Utc::now().timestamp()),
            materializing: false,
            session: Some(SessionGuard::new()),
            open: Some(CancelOnDrop::new(CancelToken::new())),
        };

        self.write_header(&pass, &kdf)?;
        self.persist()?;
        self.apply_known_hosts_after_load()?;
        self.import_system_known_hosts()?;
        self.status()
    }

    pub fn unlock(&mut self, password: String) -> Result<VaultStatus> {
        let password = Zeroizing::new(password);
        if !self.vault_initialized() {
            return Err(anyhow!("Vault ainda nao foi inicializado"));
        }

        let header = self.read_supported_header()?;

        let pass = password.trim();
        if pass.is_empty() {
            return Err(anyhow!("Senha mestre obrigatoria para este vault"));
        }

        let wrapping = derive_wrapping_key(pass, &header.kdf)?;
        let master = unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )?;

        self.open_with_master(master, &header)
    }

    pub(super) fn read_supported_header(&self) -> Result<OpenPtlBin> {
        let header = self.read_openptl_file()?;
        if header.version != CURRENT_STORAGE_VERSION {
            return Err(anyhow!(
                "Versao de openptl.bin nao suportada. Atual: {}, encontrada: {}",
                CURRENT_STORAGE_VERSION,
                header.version
            ));
        }
        Ok(header)
    }

    /// Abre o cofre com a chave mestra já desembrulhada, venha ela da senha ou
    /// do Ledger.
    pub(super) fn open_with_master(
        &mut self,
        master: Zeroizing<[u8; 32]>,
        header: &OpenPtlBin,
    ) -> Result<VaultStatus> {
        // O desembrulho já autenticou a senha: o AEAD falha se ela estiver
        // errada ou se o cabeçalho tiver sido adulterado.
        self.runtime = VaultRuntime {
            unlocked: true,
            master: Some(master),
            kdf: Some(header.kdf.clone()),
            payload: None,
            created_at: Some(header.created_at),
            materializing: false,
            session: Some(SessionGuard::new()),
            open: Some(CancelOnDrop::new(CancelToken::new())),
        };

        let mut payload = match self.read_payload_from_disk() {
            Ok(payload) => payload,
            Err(error) => {
                self.runtime = VaultRuntime::default();
                return Err(error);
            }
        };
        payload.version = CURRENT_PAYLOAD_VERSION;
        ensure_default_server(&mut payload.auth_servers);
        self.runtime.payload = Some(payload);

        // Uma materialização interrompida por queda é refeita ANTES de
        // qualquer captura: sem isto, o dado que já estava no cofre mas não no
        // diário seria reemitido como edição local com marca nova, vencendo
        // edições concorrentes dos outros aparelhos.
        self.recover_interrupted_materialization()?;
        self.apply_known_hosts_after_load()?;
        self.status()
    }

    /// Cria um cofre vazio já alinhado com o cofre remoto.
    ///
    /// Um aparelho novo precisa do mesmo cabeçalho para chegar à mesma chave
    /// mestra — sem isso ele não abriria nenhum lote. O conteúdo chega depois,
    /// pelo log; aqui só nasce o cofre local.
    pub fn init_from_remote_header(
        &mut self,
        password: &str,
        header: &crate::libs::mutations::RemoteHeader,
    ) -> Result<VaultStatus> {
        let pass = password.trim();
        if pass.is_empty() {
            return Err(anyhow!("Senha mestre obrigatoria para o cofre remoto"));
        }

        let wrapping = derive_wrapping_key(pass, &header.kdf)?;
        let master = unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )
        .map_err(|_| anyhow!("Senha mestre invalida para o cofre remoto"))?;

        self.clear_local_storage()?;

        let mut payload = VaultPayload {
            version: CURRENT_PAYLOAD_VERSION,
            ..VaultPayload::default()
        };
        ensure_default_server(&mut payload.auth_servers);

        self.runtime = VaultRuntime {
            unlocked: true,
            master: Some(master),
            kdf: Some(header.kdf.clone()),
            payload: Some(payload),
            created_at: Some(header.created_at),
            // Nada de gerar mutações para o cofre vazio: elas apagariam no
            // Drive tudo o que ainda vai ser baixado.
            materializing: true,
            session: Some(SessionGuard::new()),
            open: Some(CancelOnDrop::new(CancelToken::new())),
        };

        // O cabeçalho local reaproveita o embrulho remoto: é o mesmo segredo,
        // e re-embrulhar geraria um cabeçalho divergente sem necessidade.
        self.write_header_from_parts(&header.kdf, &header.wrapped_key, header.created_at)?;
        self.persist()?;
        self.runtime.materializing = false;
        self.apply_known_hosts_after_load()?;
        self.status()
    }

    pub fn lock(&mut self) -> VaultStatus {
        // O known_hosts de trabalho sai do disco junto: ele é o inventário de
        // servidores em claro, e deixá-lo entrega a lista a quem ler o disco ou
        // um backup.
        let _ = self.discard_working_known_hosts();
        self.runtime = VaultRuntime::default();
        VaultStatus {
            initialized: self.vault_initialized(),
            locked: true,
            recoverable: self.openptl_exists() && !self.vault_initialized(),
        }
    }

    pub fn reset_all(&mut self) -> Result<VaultStatus> {
        self.runtime = VaultRuntime::default();
        self.clear_local_storage()?;
        self.status()
    }

    pub fn verify_master_password(&self, password: &str) -> Result<()> {
        self.assert_unlocked()?;

        let normalized = password.trim();
        if normalized.is_empty() {
            return Err(anyhow!("Informe a senha mestre atual"));
        }

        let header = self.read_openptl_file()?;
        let wrapping = derive_wrapping_key(normalized, &header.kdf)?;
        unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )
        .map_err(|_| anyhow!("Senha mestre atual invalida"))?;
        Ok(())
    }

    /// Troca a senha mestre reembrulhando a chave mestra.
    ///
    /// Nenhum arquivo de dado é tocado, porque nenhum deles é cifrado com a
    /// chave da senha. Isso também é o limite da operação: quem já copiou o
    /// cabeçalho antigo continua abrindo o cofre com a senha antiga. Revogar de
    /// verdade exige trocar a chave mestra e recifrar tudo, que é outra
    /// operação e precisa de outro botão.
    pub fn change_master_password(
        &mut self,
        old_password: String,
        new_password: String,
    ) -> Result<VaultStatus> {
        let old_password = Zeroizing::new(old_password);
        let new_password = Zeroizing::new(new_password);
        self.assert_unlocked()?;
        self.verify_master_password(&old_password)?;

        let pass = normalized_password(&new_password)?;

        // Endurece o KDF de cofres antigos de graça: a troca de senha é o único
        // momento em que reescrever os parâmetros não custa nada.
        let kdf = KdfParams::recommended(random_salt());
        self.write_header(&pass, &kdf)?;
        self.runtime.kdf = Some(kdf);
        self.status()
    }

    /// Cofre de teste que o aplicativo aceita abrir: ele recusa o perfil barato
    /// da suíte.
    #[cfg(test)]
    pub fn use_release_kdf(&self, password: &str) -> Result<()> {
        let kdf = KdfParams {
            m_cost: 256 * 1024,
            t_cost: 3,
            p_cost: 1,
            salt: random_salt(),
        };
        self.write_header(password, &kdf)
    }

    /// Grava o cabeçalho embrulhando a chave mestra corrente.
    fn write_header(&self, password: &str, kdf: &KdfParams) -> Result<()> {
        let master = self.current_master()?;
        let wrapping = derive_wrapping_key(password, kdf)?;
        let wrapped = wrap_master_key(&wrapping, &master, &self.vault_id(), kdf)?;
        let created_at = self
            .runtime
            .created_at
            .unwrap_or_else(|| Utc::now().timestamp());
        self.write_header_from_parts(kdf, &wrapped, created_at)
    }

    fn write_header_from_parts(
        &self,
        kdf: &KdfParams,
        wrapped: &WrappedKey,
        created_at: i64,
    ) -> Result<()> {
        let header = OpenPtlBin {
            version: CURRENT_STORAGE_VERSION,
            kdf: kdf.clone(),
            wrapped_key: wrapped.clone(),
            created_at,
            updated_at: Utc::now().timestamp(),
        };
        write_bin_file(&self.openptl_path, &header)
    }
}

fn normalized_password(password: &str) -> Result<Zeroizing<String>> {
    let pass = password.trim();
    if pass.chars().count() < MIN_MASTER_PASSWORD {
        return Err(anyhow!(
            "A senha mestre deve ter ao menos {} caracteres",
            MIN_MASTER_PASSWORD
        ));
    }
    Ok(Zeroizing::new(pass.to_string()))
}
