//! Vault life cycle: create, open, lock and change the master password.
//!
//! The password never encrypts data. It derives, via Argon2id, a key that only
//! unwraps the random master key stored in the header — and it is that master
//! key that, through HKDF, generates the subkeys of each domain.
//!
//! That indirection is what makes changing the password a 32-byte operation on the
//! header. In the previous version the password encrypted everything directly, changing the
//! password required re-encrypting the whole vault, and re-encrypting halfway is what
//! corrupted notes, journal and synchronization.

use super::*;

/// Minimum master password length.
///
/// The remote header gives whoever has the Drive folder a target for an offline
/// dictionary. Argon2id makes each attempt more expensive, but does not save a short password.
/// The floor is a product decision: 8 characters. At 532 ms per attempt a dictionary
/// becomes expensive, but a short password remains the weak link of this model.
pub const MIN_MASTER_PASSWORD: usize = 8;

impl VaultManager {
    pub fn init(&mut self, password: String) -> Result<VaultStatus> {
        let password = Zeroizing::new(password);
        if self.vault_initialized() {
            return Err(anyhow!("Vault is already initialized"));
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
            return Err(anyhow!("Vault is not initialized yet"));
        }

        let header = self.read_supported_header()?;

        let pass = password.trim();
        if pass.is_empty() {
            return Err(anyhow!("Master password required for this vault"));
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
                "Unsupported openptl.bin version. Current: {}, found: {}",
                CURRENT_STORAGE_VERSION,
                header.version
            ));
        }
        Ok(header)
    }

    /// Opens the vault with the master key already unwrapped, whether it came from the password or
    /// from the Ledger.
    pub(super) fn open_with_master(
        &mut self,
        master: Zeroizing<[u8; 32]>,
        header: &OpenPtlBin,
    ) -> Result<VaultStatus> {
        // Unwrapping already authenticated the password: the AEAD fails if it is
        // wrong or if the header was tampered with.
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

        // A materialization interrupted by a crash is redone BEFORE any
        // capture: without this, data that was already in the vault but not in the
        // journal would be re-emitted as a local edit with a new stamp, beating concurrent
        // edits from the other devices.
        self.recover_interrupted_materialization()?;
        self.apply_known_hosts_after_load()?;
        self.status()
    }

    /// Creates an empty vault already aligned with the remote vault.
    ///
    /// A new device needs the same header to reach the same master key
    /// — without it it would open no batch. The content arrives later,
    /// through the log; here only the local vault is born.
    pub fn init_from_remote_header(
        &mut self,
        password: &str,
        header: &crate::libs::mutations::RemoteHeader,
    ) -> Result<VaultStatus> {
        let pass = password.trim();
        if pass.is_empty() {
            return Err(anyhow!("Master password required for the remote vault"));
        }

        let wrapping = derive_wrapping_key(pass, &header.kdf)?;
        let master = unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )
        .map_err(|_| anyhow!("Invalid master password for the remote vault"))?;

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
            // No generating mutations for the empty vault: they would erase on
            // Drive everything that is still going to be downloaded.
            materializing: true,
            session: Some(SessionGuard::new()),
            open: Some(CancelOnDrop::new(CancelToken::new())),
        };

        // The local header reuses the remote wrapper: it is the same secret,
        // and rewrapping would produce a divergent header for no reason.
        self.write_header_from_parts(&header.kdf, &header.wrapped_key, header.created_at)?;
        self.persist()?;
        self.runtime.materializing = false;
        self.apply_known_hosts_after_load()?;
        self.status()
    }

    pub fn lock(&mut self) -> VaultStatus {
        // The working known_hosts leaves the disk along with it: it is the inventory of
        // servers in the clear, and leaving it hands the list to whoever reads the disk or
        // a backup.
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
            return Err(anyhow!("Enter the current master password"));
        }

        let header = self.read_openptl_file()?;
        let wrapping = derive_wrapping_key(normalized, &header.kdf)?;
        unwrap_master_key(
            &wrapping,
            &header.wrapped_key,
            &self.vault_id(),
            &header.kdf,
        )
        .map_err(|_| anyhow!("Current master password is invalid"))?;
        Ok(())
    }

    /// Changes the master password by rewrapping the master key.
    ///
    /// No data file is touched, because none of them is encrypted with the
    /// password key. That is also the limit of the operation: whoever already copied the
    /// old header keeps opening the vault with the old password. Really revoking
    /// requires changing the master key and re-encrypting everything, which is another
    /// operation and needs another button.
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

        // Hardens the KDF of old vaults for free: changing the password is the only
        // moment when rewriting the parameters costs nothing.
        let kdf = KdfParams::recommended(random_salt());
        self.write_header(&pass, &kdf)?;
        self.runtime.kdf = Some(kdf);
        self.status()
    }

    /// Test vault the application agrees to open: it refuses the suite's cheap
    /// profile.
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

    /// Writes the header wrapping the current master key.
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
            "The master password must have at least {} characters",
            MIN_MASTER_PASSWORD
        ));
    }
    Ok(Zeroizing::new(pass.to_string()))
}

#[cfg(test)]
mod minimum_tests {
    use super::MIN_MASTER_PASSWORD;

    /// The screen promised six characters while the code demanded eight, so
    /// the only way to learn the real rule was to be refused by it.
    ///
    /// Reading the interface source is the cheap way to keep one number in
    /// two places honest: Slint has no access to this constant, and a
    /// sentence is not worth a property on every window to carry it.
    #[test]
    fn the_unlock_screen_states_the_real_minimum() {
        let page = include_str!("../../../ui/pages/vault.slint");
        let promised = format!("Minimum of {MIN_MASTER_PASSWORD} characters");
        assert!(
            page.contains(&promised),
            "ui/pages/vault.slint does not say {promised:?}"
        );
    }
}
