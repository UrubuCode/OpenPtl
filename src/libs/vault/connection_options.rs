//! A connection's settings, in `connection_options.bin`.
//!
//! Its own file for the reason the module's model states: `ConnectionProfile`
//! is positional, and a settings file is the one file certain to keep growing.
//!
//! The file is a cache of the mutation log, like `groups.bin`. That is what
//! makes a new setting cheap: adding a field makes this file unreadable on
//! the next build, the reader notices and rebuilds it from the log, which is
//! JSON and kept every field apart.

use super::mutations::record_into;
use super::*;
use crate::constants::CONNECTION_OPTIONS_FILE_NAME;
use crate::libs::models::{ConnectionOptions, ConnectionOptionsPayload, Forward};
use crate::libs::mutations::EntityKind;

impl VaultManager {
    /// The settings of one connection, or the defaults for one never touched.
    pub fn connection_options(&self, connection_id: &str) -> Result<ConnectionOptions> {
        Ok(self
            .read_connection_options_store()?
            .for_connection(connection_id))
    }

    /// Every connection's settings, for the screens that show more than one.
    pub fn connection_options_all(&self) -> Result<Vec<ConnectionOptions>> {
        Ok(self.read_connection_options_store()?.options)
    }

    /// Writes the settings of one connection.
    ///
    /// Settings equal to the defaults are dropped rather than stored. A
    /// record of nothing would still travel to every device and still have
    /// to be merged, and it would freeze today's defaults into the vault:
    /// improving one later would never reach whoever had merely opened the
    /// screen once.
    pub fn connection_options_save(&mut self, mut options: ConnectionOptions) -> Result<()> {
        if options.id.is_empty() {
            return Err(anyhow!("Settings belong to a connection"));
        }
        options.forwards.retain(Forward::is_complete);

        let mut payload = self.read_connection_options_store()?;
        let bare = ConnectionOptions {
            id: options.id.clone(),
            ..ConnectionOptions::default()
        };

        payload.options.retain(|held| held.id != options.id);
        if options != bare {
            payload.options.push(options);
        }
        payload.options.sort_by(|a, b| a.id.cmp(&b.id));

        self.write_connection_options_store(&payload)?;
        self.capture_mutations()
    }

    /// Forgets the settings of a connection that no longer exists.
    ///
    /// Called when the connection goes: settings left behind would come back
    /// attached to the next connection that happened to reuse the id, and
    /// would keep syncing forever with nothing to belong to.
    pub fn connection_options_forget(&mut self, connection_id: &str) -> Result<()> {
        let mut payload = self.read_connection_options_store()?;
        let before = payload.options.len();
        payload.options.retain(|held| held.id != connection_id);
        if payload.options.len() == before {
            return Ok(());
        }
        self.write_connection_options_store(&payload)?;
        self.capture_mutations()
    }

    fn connection_options_path(&self) -> PathBuf {
        self.storage_root.join(CONNECTION_OPTIONS_FILE_NAME)
    }

    pub(super) fn read_connection_options_store(&self) -> Result<ConnectionOptionsPayload> {
        self.assert_unlocked()?;
        let path = self.connection_options_path();
        if !path.exists() {
            return Ok(ConnectionOptionsPayload::default());
        }
        let key = self.local_file_key()?;
        let decoded = read_bin_file(&path).and_then(|encrypted: EncryptedBin| {
            decrypt_bin_payload(
                &encrypted,
                &key,
                &self.aad_for(CONNECTION_OPTIONS_FILE_NAME, ""),
                CONNECTION_OPTIONS_FILE_NAME,
            )
        });
        match decoded {
            Ok(payload) => Ok(payload),
            // Written by a build that knew fewer settings, or truncated.
            //
            // BOTH layers are covered on purpose. A new field breaks the
            // inner payload, which is the expected case; a half-written file
            // breaks the outer envelope, which is rarer and costs the same.
            //
            // Returning the defaults here would be the disaster, not the
            // repair: `logical_snapshot` would read no settings,
            // `record_local` would emit the deletion of all of them, and
            // every other device would lose what this one merely could not
            // parse.
            Err(_) => self.connection_options_from_log(),
        }
    }

    /// The settings as the log knows them.
    fn connection_options_from_log(&self) -> Result<ConnectionOptionsPayload> {
        let state = self.read_mutation_store()?.state;
        let mut options = Vec::new();
        for (id, object) in state.live_records(EntityKind::ConnectionOptions) {
            options.push(record_into::<ConnectionOptions>(
                ConnectionOptions::default(),
                &id,
                &object,
            )?);
        }
        options.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(ConnectionOptionsPayload {
            version: crate::libs::models::CONNECTION_OPTIONS_VERSION,
            options,
        })
    }

    pub(super) fn write_connection_options_store(
        &self,
        payload: &ConnectionOptionsPayload,
    ) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(CONNECTION_OPTIONS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.connection_options_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::constants::MUTATION_SCHEMA_VERSION;
    use crate::libs::models::{Forward, ForwardKind};
    use tempfile::{tempdir, TempDir};

    const PASSWORD: &str = "senha-mestra-longa";

    fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        (dir, vault)
    }

    fn configured(id: &str) -> ConnectionOptions {
        ConnectionOptions {
            id: id.to_string(),
            keepalive_seconds: 30,
            ..ConnectionOptions::default()
        }
    }

    #[test]
    fn a_connection_nobody_configured_reads_as_the_defaults() {
        let (_dir, manager) = open_vault();
        let options = manager.connection_options("abc").expect("read");
        assert_eq!(options.id, "abc");
        assert_eq!(options.keepalive_seconds, 0);
    }

    #[test]
    fn what_was_written_comes_back() {
        let (_dir, mut manager) = open_vault();
        manager
            .connection_options_save(configured("abc"))
            .expect("save");
        assert_eq!(
            manager
                .connection_options("abc")
                .expect("read")
                .keepalive_seconds,
            30
        );
    }

    /// Storing a record of nothing would travel to every device, be merged
    /// by every device, and freeze today's defaults into the vault.
    #[test]
    fn settings_equal_to_the_defaults_are_not_stored() {
        let (_dir, mut manager) = open_vault();
        manager
            .connection_options_save(configured("abc"))
            .expect("save");
        manager
            .connection_options_save(ConnectionOptions {
                id: "abc".into(),
                ..ConnectionOptions::default()
            })
            .expect("save");
        assert!(manager.connection_options_all().expect("read").is_empty());
    }

    /// A tunnel with no port cannot be opened, and keeping it would mean
    /// showing a row that silently does nothing.
    #[test]
    fn an_unfinished_tunnel_is_not_stored() {
        let (_dir, mut manager) = open_vault();
        let mut options = configured("abc");
        options.forwards = vec![
            Forward {
                id: "a".into(),
                kind: ForwardKind::Local,
                bind_port: 8080,
                target_host: "10.0.0.1".into(),
                target_port: 80,
                ..Forward::default()
            },
            Forward {
                id: "b".into(),
                kind: ForwardKind::Local,
                bind_port: 9090,
                ..Forward::default()
            },
        ];
        manager.connection_options_save(options).expect("save");

        let stored = manager.connection_options("abc").expect("read");
        assert_eq!(stored.forwards.len(), 1);
        assert_eq!(stored.forwards[0].id, "a");
    }

    #[test]
    fn settings_go_away_with_their_connection() {
        let (_dir, mut manager) = open_vault();
        manager
            .connection_options_save(configured("abc"))
            .expect("save");
        manager.connection_options_forget("abc").expect("forget");
        assert!(manager.connection_options_all().expect("read").is_empty());
    }

    /// The file is a cache. A build that knows one more setting cannot read
    /// it, and must rebuild it from the log instead of reporting none — the
    /// difference between the two is every other device losing its settings.
    ///
    /// The file written here is a VALID envelope whose inner payload has a
    /// shape this build does not know, which is exactly what one more field
    /// produces. Corrupting the envelope instead would prove a different,
    /// easier thing.
    #[test]
    fn a_file_from_a_later_format_is_rebuilt_from_the_log() {
        #[derive(serde::Serialize)]
        struct FromTheFuture {
            version: u32,
            options: Vec<ConnectionOptions>,
            a_setting_this_build_never_heard_of: String,
        }

        let (dir, mut manager) = open_vault();
        manager
            .connection_options_save(configured("abc"))
            .expect("save");

        let file = dir.path().join("cofre").join(CONNECTION_OPTIONS_FILE_NAME);
        assert!(file.exists(), "the settings file was never written");

        let key = manager.local_file_key().expect("key");
        let envelope = encrypt_bin_payload(
            &FromTheFuture {
                version: 99,
                options: Vec::new(),
                a_setting_this_build_never_heard_of: "x".into(),
            },
            &key,
            &manager.aad_for(CONNECTION_OPTIONS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )
        .expect("encrypt");
        write_bin_file(&file, &envelope).expect("write");

        let rebuilt = manager.connection_options("abc").expect("read");
        assert_eq!(rebuilt.keepalive_seconds, 30);
    }

    /// A half-written file must not be read as "there are no settings"
    /// either: the next capture would tell every other device to delete them.
    #[test]
    fn a_truncated_file_is_rebuilt_from_the_log() {
        let (dir, mut manager) = open_vault();
        manager
            .connection_options_save(configured("abc"))
            .expect("save");

        let file = dir.path().join("cofre").join(CONNECTION_OPTIONS_FILE_NAME);
        std::fs::write(&file, b"half a file").expect("truncate it");

        let rebuilt = manager.connection_options("abc").expect("read");
        assert_eq!(rebuilt.keepalive_seconds, 30);
    }

    /// Settings are the reason version 6 exists, so only a batch that
    /// carries them may ask the other devices to update.
    #[test]
    fn only_settings_ask_for_the_newest_schema() {
        let (_dir, mut manager) = open_vault();
        let session = manager.begin_sync().expect("session");
        let newest = |vault: &VaultManager| -> Option<u32> {
            let batches = vault.pending_batches(&session).expect("batches");
            batches.iter().map(|batch| batch.schema_version).max()
        };

        assert!(newest(&manager).unwrap_or(0) < MUTATION_SCHEMA_VERSION);
        manager
            .connection_options_save(configured("abc"))
            .expect("save");
        assert_eq!(newest(&manager), Some(MUTATION_SCHEMA_VERSION));
    }
}
