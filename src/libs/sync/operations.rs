use super::*;
// Só os testes de nome de arquivo, no fim deste módulo, usam o prefixo.
#[cfg(test)]
use crate::constants::REMOTE_SNAPSHOT_PREFIX;

impl SyncManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Destino sobre o qual as próximas operações agem.
    pub fn use_target(&mut self, target: SyncTarget) {
        self.target = target;
    }

    pub async fn delete_remote_backup(
        &mut self,
        server_address: &str,
        fallback_addresses: &[String],
        vault_id: &str,
    ) -> Result<()> {
        let access_token =
            access_token_from_refresh_with_fallback(server_address, fallback_addresses).await?;
        let store = DriveStore::with_token(access_token);
        steps::delete_backup(&store, vault_id).await
    }

    pub async fn google_login(
        &mut self,
        cancel: &CancelToken,
        reporter: &Reporter,
        server_address: &str,
        client_id: Option<String>,
    ) -> Result<SyncState> {
        let pending = SyncState {
            connected: false,
            status: "running".to_string(),
            message: BackendMessage::key("sync_login_opening_browser"),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        };
        reporter.status(pending.clone());

        // Callback por porta local em todas as plataformas. O frontend Tauri
        // usava deep link no Windows, que dependia de um plugin que não existe
        // mais aqui; o loopback é também o recomendado para apps desktop.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("Falha ao abrir porta local para callback")?;
        let local_port = listener.local_addr()?.port();
        let callback_url = format!("http://localhost:{}/callback", local_port);
        // Segredos deste login, gerados ANTES de abrir o navegador: o `state`
        // volta e e conferido, e a chave cifra o payload do callback.
        let secrets = LoginSecrets::fresh();
        let mut login_url = format!(
            "{}/auth/google?local_callback={}&state={}&k={}",
            server_address,
            urlencoding::encode(&callback_url),
            urlencoding::encode(&secrets.state),
            urlencoding::encode(&secrets.key_param())
        );
        if let Some(id) = &client_id {
            login_url.push_str(&format!("&client_id={}", urlencoding::encode(id)));
        }

        open_login_url(&login_url)?;
        let result = tokio::select! {
            result = tokio::time::timeout(AUTH_CALLBACK_TIMEOUT, wait_for_callback(&listener, &secrets)) => {
                finalize_auth_result(reporter, result)?
            }
            _ = cancel.cancelled() => {
                let state = cancelled_state();
                reporter.status(state.clone());
                state
            }
        };
        Ok(result)
    }

    /// Login no GitHub pelo fluxo de dispositivo. O código e o endereço de
    /// confirmação chegam à interface pelo `reporter`.
    pub async fn github_login(
        &mut self,
        cancel: &CancelToken,
        reporter: &Reporter,
    ) -> Result<SyncState> {
        github_auth::device_login(cancel, reporter).await
    }

    /// Baixa o que ainda não foi visto e devolve para o cofre aplicar.
    pub async fn fetch_remote(
        &mut self,
        reporter: &Reporter,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        seen: &BTreeSet<String>,
    ) -> Result<RemoteFetch> {
        let store = self.store().await?;
        steps::fetch_remote(store.as_ref(), reporter, key, vault_id, cancel, seen).await
    }

    /// Prepara o destino do envio: resolve a pasta e garante o cabeçalho.
    pub async fn begin_push(
        &mut self,
        vault_id: &str,
        header: &RemoteHeader,
    ) -> Result<PushTarget> {
        let store = self.store().await?;
        let folder = steps::prepare_push(store.as_ref(), vault_id, header).await?;
        Ok(PushTarget { store, folder })
    }

    /// Envia um lote e devolve o id do arquivo criado.
    pub async fn push_one(
        &mut self,
        target: &PushTarget,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        batch: &MutationBatch,
    ) -> Result<String> {
        steps::push_batch(
            target.store.as_ref(),
            &target.folder,
            key,
            vault_id,
            cancel,
            batch,
        )
        .await
    }

    /// Publica um snapshot e apaga os lotes que ele resume.
    pub async fn compact(
        &mut self,
        reporter: &Reporter,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        snapshot: &RemoteSnapshot,
        absorbed: &BTreeSet<String>,
    ) -> Result<String> {
        let store = self.store().await?;
        steps::compact(
            store.as_ref(),
            reporter,
            key,
            vault_id,
            cancel,
            snapshot,
            absorbed,
        )
        .await
    }

    /// Diz se há cofre no destino e devolve o cabeçalho, que carrega o salt
    /// necessário para validar a senha mestre num aparelho novo.
    pub async fn probe_remote(&mut self, vault_id: &str) -> Result<Option<RemoteHeader>> {
        let store = self.store().await?;
        steps::probe(store.as_ref(), vault_id).await
    }

    /// Cofres que existem no destino deste usuario.
    pub async fn remote_vaults(&mut self) -> Result<Vec<String>> {
        let store = self.store().await?;
        store.list_vaults().await
    }

    /// Endereços do servidor de auth, guardados para as chamadas seguintes.
    pub fn use_servers(&mut self, address: String, fallbacks: Vec<String>) {
        set_auth_endpoints(address, fallbacks);
    }

    /// Armazenamento sobre o qual as próximas operações agem, já com a
    /// credencial renovada.
    async fn store(&self) -> Result<Box<dyn RemoteStore>> {
        match self.target.destination {
            SyncDestination::Drive => {
                let (address, fallbacks) = auth_endpoints();
                let access_token =
                    access_token_from_refresh_with_fallback(&address, &fallbacks).await?;
                Ok(Box::new(DriveStore::with_token(access_token)))
            }
            SyncDestination::GitHub => {
                let access_token = github_auth::access_token().await?;
                let store =
                    GitHubStore::connect(&access_token, self.target.repository.as_deref()).await?;
                Ok(Box::new(store))
            }
        }
    }
}

/// Quem está logado no destino dado.
pub fn logged_user_at(destination: SyncDestination) -> Option<SyncLoggedUser> {
    match destination {
        SyncDestination::Drive => logged_user(),
        SyncDestination::GitHub => github_auth::logged_user(),
    }
}

/// Apaga a sessão guardada do destino dado. A do outro destino fica.
pub fn clear_local_auth_at(destination: SyncDestination) {
    match destination {
        SyncDestination::Drive => clear_local_auth(),
        SyncDestination::GitHub => github_auth::clear_session(),
    }
}

/// Quem está logado, lido direto do keychain.
///
/// Função livre, fora do `SyncManager`: ela só toca o keychain, e exigir o
/// mutex fazia a interface mostrar "desconectado" a cada 500 ms durante uma
/// rodada, porque o `try_lock` falhava.
pub fn logged_user() -> Option<SyncLoggedUser> {
    let email = load_user_field(KEYRING_USER_EMAIL)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let name = load_user_field(KEYRING_USER_NAME)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let picture_url = load_user_field(KEYRING_USER_PICTURE)
        .ok()
        .filter(|value| !value.trim().is_empty());

    if email.is_none() && name.is_none() && picture_url.is_none() {
        return None;
    }

    Some(SyncLoggedUser {
        name,
        email,
        picture_url,
    })
}

/// Apaga a sessão do Google guardada no keychain.
///
/// Também livre: com `try_lock` o logout virava no-op silencioso durante uma
/// rodada ou um login.
pub fn clear_local_auth() {
    delete_keyring_field(KEYRING_REFRESH_TOKEN);
    delete_keyring_field(KEYRING_USER_EMAIL);
    delete_keyring_field(KEYRING_USER_NAME);
    delete_keyring_field(KEYRING_USER_PICTURE);
}
/// Destino de um envio: pasta ja resolvida e credencial ja obtida.
///
/// Existe para que a rodada resolva a pasta uma vez e confirme cada lote
/// logo apos o upload, em vez de confirmar todos no fim.
pub struct PushTarget {
    store: Box<dyn RemoteStore>,
    folder: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::REMOTE_HEADER_PREFIX;

    #[test]
    fn a_batch_file_name_round_trips_through_its_id() {
        let id = Uuid::now_v7();
        assert_eq!(batch_id_from_name(&format!("{id}.bin")), Some(id));
    }

    #[test]
    fn a_snapshot_is_never_mistaken_for_a_batch() {
        let id = Uuid::now_v7();
        let name = format!("{REMOTE_SNAPSHOT_PREFIX}{id}.bin");
        assert_eq!(batch_id_from_name(&name), None);
        assert_eq!(snapshot_id_from_name(&name), Some(id));
    }

    #[test]
    fn the_header_is_neither_a_batch_nor_a_snapshot() {
        assert_eq!(
            batch_id_from_name(&format!("{}x.bin", REMOTE_HEADER_PREFIX)),
            None
        );
        assert_eq!(
            snapshot_id_from_name(&format!("{}x.bin", REMOTE_HEADER_PREFIX)),
            None
        );
    }
    /// O nome do snapshot tem de bater com o id de dentro do payload.
    #[test]
    fn snapshot_name_must_match_the_id_inside() {
        let id = Uuid::now_v7();
        let name = format!("{}{}.bin", REMOTE_SNAPSHOT_PREFIX, id);
        assert_eq!(snapshot_id_from_name(&name), Some(id));

        let other = Uuid::now_v7();
        let renamed = format!("{}{}.bin", REMOTE_SNAPSHOT_PREFIX, other);
        assert_ne!(
            snapshot_id_from_name(&renamed),
            Some(id),
            "renomear o arquivo nao pode passar pela validacao"
        );

        assert_eq!(snapshot_id_from_name("snapshot-nao-uuid.bin"), None);
        assert_eq!(snapshot_id_from_name(&format!("{}.bin", id)), None);
    }
}
