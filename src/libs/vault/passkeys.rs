//! Passkeys, in `passkeys.bin`.
//!
//! Like the logins, the file is decrypted on every request and does not stay in memory.

use super::*;
use crate::constants::PASSKEYS_FILE_NAME;
use crate::libs::models::{Passkey, PasskeysBinPayload};
use crate::libs::mutations::{EntityKind, MutationStore};

impl VaultManager {
    /// By domain and then account.
    pub fn passkeys(&self) -> Result<Vec<Passkey>> {
        let mut passkeys = self.read_passkeys_store()?.passkeys;
        passkeys.sort_by_key(|item| (item.rp_id.clone(), item.username.to_lowercase()));
        Ok(passkeys)
    }

    pub fn passkey_add(&mut self, mut passkey: Passkey) -> Result<Passkey> {
        let mut payload = self.read_passkeys_store()?;
        passkey.created_at = Utc::now().timestamp();
        payload.passkeys.push(passkey.clone());
        self.write_passkeys_store(&payload)?;
        self.capture_mutations()?;
        Ok(passkey)
    }

    pub fn passkey_delete(&mut self, id: &str) -> Result<()> {
        let mut payload = self.read_passkeys_store()?;
        let before = payload.passkeys.len();
        payload.passkeys.retain(|item| item.id != id);
        if payload.passkeys.len() == before {
            return Err(anyhow!("Passkey not found"));
        }
        self.write_passkeys_store(&payload)?;
        self.capture_mutations()
    }

    /// The journal has keys, but the file was never written here. The same case
    /// as `site_logins_unwritten`: without this, updating the application would erase the
    /// keys of every device.
    pub(super) fn passkeys_unwritten(&self, store: &MutationStore) -> bool {
        !self.passkeys_path().exists() && !store.state.live_records(EntityKind::Passkey).is_empty()
    }

    fn passkeys_path(&self) -> PathBuf {
        self.storage_root.join(PASSKEYS_FILE_NAME)
    }

    pub(super) fn read_passkeys_store(&self) -> Result<PasskeysBinPayload> {
        self.assert_unlocked()?;
        let path = self.passkeys_path();
        if !path.exists() {
            return Ok(PasskeysBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                passkeys: Vec::new(),
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(PASSKEYS_FILE_NAME, ""),
            PASSKEYS_FILE_NAME,
        )
    }

    pub(super) fn write_passkeys_store(&self, payload: &PasskeysBinPayload) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(PASSKEYS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.passkeys_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::constants::{
        MUTATION_BASE_SCHEMA_VERSION, MUTATION_LOGIN_SCHEMA_VERSION,
        MUTATION_PASSKEY_SCHEMA_VERSION,
    };
    use crate::libs::models::SiteLogin;
    use crate::libs::passkey::generate;
    use tempfile::{tempdir, TempDir};

    const PASSWORD: &str = "senha-mestra-longa";

    fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        (dir, vault)
    }

    fn add(vault: &mut VaultManager) -> Passkey {
        let passkey = generate("exemplo.com".into());
        vault.passkey_add(passkey).expect("create")
    }

    #[test]
    fn a_passkey_is_encrypted_and_survives_cleanup_and_locking() {
        let (dir, mut vault) = open_vault();
        let saved = add(&mut vault);
        let path = dir.path().join("cofre").join(PASSKEYS_FILE_NAME);
        let raw = fs::read(&path).expect("file");
        for clear in [saved.secret.expose(), "exemplo.com"] {
            let found = raw
                .windows(clear.len())
                .any(|part| part == clear.as_bytes());
            assert!(!found, "in the clear on disk");
        }
        vault.persist().expect("persist");
        vault.lock();
        assert!(vault.passkeys().is_err());
        vault.unlock(PASSWORD.into()).expect("open");
        assert_eq!(
            vault.passkeys().expect("read"),
            std::slice::from_ref(&saved)
        );

        vault.passkey_delete(&saved.id).expect("delete");
        assert!(vault.passkeys().expect("read").is_empty());
        assert!(vault.passkey_delete(&saved.id).is_err());
    }

    /// Switching devices with the journal already full erases nothing.
    #[test]
    fn passkeys_travel_and_a_missing_file_is_rebuilt() {
        let (_a, mut first) = open_vault();
        let (dir, mut second) = open_vault();
        let saved = add(&mut first);
        let session = first.begin_sync().expect("session");
        let batches: Vec<_> = first
            .pending_batches(&session)
            .expect("batches")
            .into_iter()
            .map(|batch| (batch.mutation_id.to_string(), batch))
            .collect();
        let session = second.begin_sync().expect("session");
        second
            .ingest_remote(&session, &batches, Vec::new())
            .expect("receive");
        assert_eq!(
            second.passkeys().expect("arrived"),
            std::slice::from_ref(&saved)
        );

        fs::remove_file(dir.path().join("cofre").join(PASSKEYS_FILE_NAME)).expect("erase");
        second.note_save(Note::default()).expect("another change");
        assert_eq!(second.passkeys().expect("came back"), [saved]);
    }

    /// Only whoever receives a passkey needs the new application.
    #[test]
    fn only_passkeys_ask_for_the_newest_schema() {
        let (_dir, mut vault) = open_vault();
        let login = SiteLogin {
            title: "Exemplo".into(),
            ..SiteLogin::default()
        };
        vault.site_login_save(login).expect("login");
        let session = vault.begin_sync().expect("session");
        let snapshot = |vault: &VaultManager| {
            let snapshot = vault.snapshot_for_compaction(&session).expect("snapshot");
            snapshot.schema_version
        };
        assert_eq!(snapshot(&vault), MUTATION_LOGIN_SCHEMA_VERSION);
        add(&mut vault);
        assert_eq!(snapshot(&vault), MUTATION_PASSKEY_SCHEMA_VERSION);

        for batch in vault.pending_batches(&session).expect("batches") {
            let newest = batch.ops.iter().map(|op| match op.entity() {
                EntityKind::Passkey => MUTATION_PASSKEY_SCHEMA_VERSION,
                EntityKind::SiteLogin => MUTATION_LOGIN_SCHEMA_VERSION,
                _ => MUTATION_BASE_SCHEMA_VERSION,
            });
            assert_eq!(Some(batch.schema_version), newest.max());
        }
    }

    /// Bytes of version 1: if it breaks, create another file instead of changing the
    /// struct.
    #[test]
    fn the_first_format_keeps_opening() {
        let payload = PasskeysBinPayload {
            version: 1,
            passkeys: vec![Passkey {
                id: "a".into(),
                rp_id: "b".into(),
                rp_name: "c".into(),
                user_handle: "d".into(),
                username: "e".into(),
                display_name: "f".into(),
                secret: "g".into(),
                created_at: 1,
            }],
        };
        let bytes = b"\x01\x01\x01a\x01b\x01c\x01d\x01e\x01f\x01g\x02";
        assert_eq!(encode_bin(&payload).expect("encode"), bytes);
        let read: PasskeysBinPayload = decode_bin(bytes, "v1").expect("read");
        assert_eq!(read.passkeys, payload.passkeys);
    }
}
