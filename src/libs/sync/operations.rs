use super::*;
// Only the file-name tests, at the end of this module, use the prefix.
#[cfg(test)]
use crate::constants::REMOTE_SNAPSHOT_PREFIX;

impl SyncManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Destination the next operations act on.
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

        // Local-port callback on every platform. The Tauri frontend used a deep link
        // on Windows, which depended on a plugin that no longer exists here; the
        // loopback is also the one recommended for desktop apps.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("Failed to open a local port for the callback")?;
        let local_port = listener.local_addr()?.port();
        let callback_url = format!("http://localhost:{}/callback", local_port);
        // Secrets of this login, generated BEFORE opening the browser: the `state`
        // comes back and is checked, and the key encrypts the callback payload.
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

    /// GitHub login through the device flow. The code and the confirmation
    /// address reach the interface through the `reporter`.
    pub async fn github_login(
        &mut self,
        cancel: &CancelToken,
        reporter: &Reporter,
    ) -> Result<SyncState> {
        github_auth::device_login(cancel, reporter).await
    }

    /// Downloads what has not been seen yet and hands it to the vault to apply.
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

    /// Prepares the upload destination: resolves the folder and ensures the header.
    pub async fn begin_push(
        &mut self,
        vault_id: &str,
        header: &RemoteHeader,
    ) -> Result<PushTarget> {
        let store = self.store().await?;
        let folder = steps::prepare_push(store.as_ref(), vault_id, header).await?;
        Ok(PushTarget { store, folder })
    }

    /// Uploads a batch and returns the id of the file created.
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

    /// Publishes a snapshot and deletes the batches it summarizes.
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

    /// Says whether there is a vault at the destination and returns the header, which carries the salt
    /// needed to validate the master password on a new device.
    pub async fn probe_remote(&mut self, vault_id: &str) -> Result<Option<RemoteHeader>> {
        let store = self.store().await?;
        steps::probe(store.as_ref(), vault_id).await
    }

    /// Vaults that exist at this user's destination.
    pub async fn remote_vaults(&mut self) -> Result<Vec<String>> {
        let store = self.store().await?;
        store.list_vaults().await
    }

    /// Auth server addresses, kept for the following calls.
    pub fn use_servers(&mut self, address: String, fallbacks: Vec<String>) {
        set_auth_endpoints(address, fallbacks);
    }

    /// Storage the next operations act on, already with the renewed
    /// credential.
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

/// Who is logged in at the given destination.
pub fn logged_user_at(destination: SyncDestination) -> Option<SyncLoggedUser> {
    match destination {
        SyncDestination::Drive => logged_user(),
        SyncDestination::GitHub => github_auth::logged_user(),
    }
}

/// Deletes the stored session of the given destination. The other destination's stays.
pub fn clear_local_auth_at(destination: SyncDestination) {
    match destination {
        SyncDestination::Drive => clear_local_auth(),
        SyncDestination::GitHub => github_auth::clear_session(),
    }
}

/// Who is logged in, read straight from the keychain.
///
/// A free function, outside the `SyncManager`: it only touches the keychain,
/// and requiring the mutex made the interface show "disconnected" every 500 ms
/// during a round, because `try_lock` failed.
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

/// Deletes the Google session stored in the keychain.
///
/// Also free: with `try_lock` the logout became a silent no-op during a round
/// or a login.
pub fn clear_local_auth() {
    delete_keyring_field(KEYRING_REFRESH_TOKEN);
    delete_keyring_field(KEYRING_USER_EMAIL);
    delete_keyring_field(KEYRING_USER_NAME);
    delete_keyring_field(KEYRING_USER_PICTURE);
}
/// Destination of an upload: folder already resolved and credential already obtained.
///
/// It exists so that the round resolves the folder once and confirms each batch
/// right after the upload, instead of confirming them all at the end.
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
    /// The snapshot name has to match the id inside the payload.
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
            "renaming the file must not get past the validation"
        );

        assert_eq!(snapshot_id_from_name("snapshot-nao-uuid.bin"), None);
        assert_eq!(snapshot_id_from_name(&format!("{}.bin", id)), None);
    }
}
