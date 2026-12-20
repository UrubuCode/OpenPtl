use crate::libs::known_hosts::{parse_trusted_hosts, render_trusted_hosts, TrustedHost};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::*;
use crate::libs::models::{
    ConnectionOptions, ConnectionOptionsPayload, Group, GroupsBinPayload, NotesBinPayload, Passkey,
    PasskeysBinPayload, Placement, SiteLogin, SiteLoginsBinPayload,
};
use crate::libs::mutations::{
    EntityKind, LogicalSnapshot, MutationBatch, MutationStore, RemoteSnapshot,
};

/// Domains that cross devices.
///
/// `window_state` and the synchronization metadata are left out on purpose: they are
/// state of the device, and synchronizing them would make the phone drag the desktop's
/// window along.
const SYNCED_KINDS: [EntityKind; 11] = [
    EntityKind::Connection,
    EntityKind::Keychain,
    EntityKind::Note,
    EntityKind::AuthServer,
    EntityKind::Settings,
    // One record per host. With `KnownHosts` here, the journal ignored the hosts
    // silently and the first change coming from outside erased them from the vault.
    EntityKind::KnownHost,
    EntityKind::SiteLogin,
    EntityKind::Passkey,
    EntityKind::Group,
    EntityKind::Placement,
    EntityKind::ConnectionOptions,
];

impl VaultManager {
    /// Vault identifier: the name of the directory it lives in.
    pub fn vault_id(&self) -> String {
        self.storage_root
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub fn device_id(&self) -> Result<uuid::Uuid> {
        Ok(self.read_mutation_store()?.device_id)
    }

    /// The journal uses the same envelope as the remote objects, with a JSON body.
    ///
    /// The rest of the vault is bincode, but the CRDT map stores field values
    /// as `serde_json::Value`, which a positional format cannot read
    /// back — it has to be self-describing.
    pub(super) fn read_mutation_store(&self) -> Result<MutationStore> {
        if !self.mutations_path.exists() {
            return Ok(MutationStore::new());
        }
        let key = self.journal_key()?;
        let bytes = fs::read(&self.mutations_path)
            .with_context(|| format!("Failed to read file {}", self.mutations_path.display()))?;
        decrypt_remote_blob(&bytes, &key, &self.aad_for(MUTATIONS_FILE_NAME, ""))
            .context("Failed to decode mutations.bin")
    }

    pub(super) fn write_mutation_store(&self, store: &MutationStore) -> Result<()> {
        let key = self.journal_key()?;
        let bytes = encrypt_remote_blob(store, &key, &self.aad_for(MUTATIONS_FILE_NAME, ""))?;
        if let Some(parent) = self.mutations_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory {}", parent.display()))?;
        }
        write_atomic(&self.mutations_path, &bytes)
    }

    /// Logical snapshot of what the vault holds now.
    fn logical_snapshot(&self) -> Result<LogicalSnapshot> {
        let payload = self.payload()?;
        let mut snapshot = LogicalSnapshot::new(SYNCED_KINDS.to_vec());

        for profile in &payload.connections {
            snapshot.insert(EntityKind::Connection, &profile.id, profile)?;
        }
        for entry in &payload.keychain {
            snapshot.insert(EntityKind::Keychain, &entry.id, entry)?;
        }
        // Servers coming from the official list do not enter the log: they are
        // fetched from GitHub on every login, and replicating them would make the list
        // fight with its origin.
        for server in payload.auth_servers.iter().filter(|item| !item.from_remote) {
            snapshot.insert(EntityKind::AuthServer, &server.id, server)?;
        }
        snapshot.insert(EntityKind::Settings, "", &payload.settings)?;

        for note in &self.read_notes_store()?.notes {
            snapshot.insert(EntityKind::Note, &note.id, note)?;
        }

        for login in &self.read_site_logins_store()?.logins {
            snapshot.insert(EntityKind::SiteLogin, &login.id, login)?;
        }

        for passkey in &self.read_passkeys_store()?.passkeys {
            snapshot.insert(EntityKind::Passkey, &passkey.id, passkey)?;
        }

        for options in &self.read_connection_options_store()?.options {
            snapshot.insert(EntityKind::ConnectionOptions, &options.id, options)?;
        }

        let folders = self.read_groups_store()?;
        for group in &folders.groups {
            snapshot.insert(EntityKind::Group, &group.id, group)?;
        }
        for place in &folders.places {
            snapshot.insert(EntityKind::Placement, &place.id, place)?;
        }

        // One record per host, not the whole file in one field. Revoking a
        // host stops depending on rewriting the other hosts' lines.
        for host in parse_trusted_hosts(&self.read_known_hosts_store()?) {
            let id = host.record_id();
            snapshot.insert(EntityKind::KnownHost, &id, &host)?;
        }

        Ok(snapshot)
    }

    /// Compares the vault with the log and queues a batch when something changed.
    ///
    /// The queue is local: the change already takes effect on this device before any
    /// network. Sending first and only then applying would make the application
    /// unusable offline, with no security gain at all — Drive cannot
    /// reject a conflicting upload.
    pub(super) fn capture_mutations(&mut self) -> Result<()> {
        if self.runtime.materializing || !self.runtime.unlocked {
            return Ok(());
        }

        let mut store = self.read_mutation_store()?;

        // A pending materialization means the journal is ahead of the
        // vault. Capturing here would compare the OLD vault against the NEW state
        // of the journal and emit the regression as a local edit, undoing
        // what had just arrived from the other devices. Redo it before capturing.
        //
        // The runtime mark does not cover this case: it goes back to `false` when
        // materialization fails with an error, and not only when the process crashes.
        if store.needs_materialize || self.files_unwritten(&store) {
            self.materialize_from_store(&store)?;
            store = self.read_mutation_store()?;
        }

        let snapshot = self.logical_snapshot()?;
        if store.record_local(&self.vault_id(), &snapshot).is_none() {
            return Ok(());
        }
        self.write_mutation_store(&store)
    }

    /// The journal knows a domain whose file this device never wrote.
    fn files_unwritten(&self, store: &MutationStore) -> bool {
        self.site_logins_unwritten(store)
            || self.passkeys_unwritten(store)
            || self.groups_unwritten(store)
    }

    /// Redoes a materialization that a crash interrupted.
    ///
    /// The journal is the source: it was written before the vault, precisely so
    /// that this path exists.
    pub(super) fn recover_interrupted_materialization(&mut self) -> Result<()> {
        let store = self.read_mutation_store()?;
        if !store.needs_materialize && !self.files_unwritten(&store) {
            return Ok(());
        }
        self.materialize_from_store(&store)
    }

    /// Rewrites the vault from the log, in a recoverable way.
    ///
    /// The order matters: the journal goes to disk FIRST, with the mark on,
    /// because it is what holds the state the vault will be rewritten from. Only
    /// after the vault is written is the mark turned off.
    pub(super) fn materialize_from_store(&mut self, store: &MutationStore) -> Result<()> {
        self.assert_unlocked()?;

        let mut marked = store.clone();
        marked.needs_materialize = true;
        self.write_mutation_store(&marked)?;

        self.runtime.materializing = true;
        let outcome = self.materialize_inner(store);
        self.runtime.materializing = false;
        outcome?;

        let mut done = store.clone();
        done.needs_materialize = false;
        self.write_mutation_store(&done)
    }

    fn materialize_inner(&mut self, store: &MutationStore) -> Result<()> {
        let state = &store.state;
        let mut connections = Vec::new();
        for (id, object) in state.live_records(EntityKind::Connection) {
            let mut profile: ConnectionProfile =
                record_into(ConnectionProfile::default(), &id, &object)?;
            profile.normalize_protocols();
            connections.push(profile);
        }

        let mut keychain = Vec::new();
        for (id, object) in state.live_records(EntityKind::Keychain) {
            keychain.push(record_into::<KeychainEntry>(
                KeychainEntry::default(),
                &id,
                &object,
            )?);
        }

        let mut local_servers = Vec::new();
        for (id, object) in state.live_records(EntityKind::AuthServer) {
            local_servers.push(record_into::<AuthServer>(
                AuthServer::default_server(),
                &id,
                &object,
            )?);
        }

        let mut notes = Vec::new();
        for (id, object) in state.live_records(EntityKind::Note) {
            notes.push(record_into::<Note>(Note::default(), &id, &object)?);
        }

        let mut logins = Vec::new();
        for (id, object) in state.live_records(EntityKind::SiteLogin) {
            logins.push(record_into::<SiteLogin>(
                SiteLogin::default(),
                &id,
                &object,
            )?);
        }

        let mut passkeys = Vec::new();
        for (id, object) in state.live_records(EntityKind::Passkey) {
            passkeys.push(record_into::<Passkey>(Passkey::default(), &id, &object)?);
        }

        let mut groups = Vec::new();
        for (id, object) in state.live_records(EntityKind::Group) {
            groups.push(record_into::<Group>(Group::default(), &id, &object)?);
        }
        let mut places = Vec::new();
        for (id, object) in state.live_records(EntityKind::Placement) {
            places.push(record_into::<Placement>(
                Placement::default(),
                &id,
                &object,
            )?);
        }

        let mut connection_options = Vec::new();
        for (id, object) in state.live_records(EntityKind::ConnectionOptions) {
            connection_options.push(record_into::<ConnectionOptions>(
                ConnectionOptions::default(),
                &id,
                &object,
            )?);
        }

        let settings = match state.singleton(EntityKind::Settings) {
            Some(object) => record_into::<AppSettings>(AppSettings::default(), "", &object)?,
            None => self.payload()?.settings.clone(),
        };

        // Rebuilds the file from the live records, in deterministic
        // order: the order of `live_records` is by id, which is a hash.
        let mut hosts = Vec::new();
        for (id, object) in state.live_records(EntityKind::KnownHost) {
            hosts.push(record_into::<TrustedHost>(
                TrustedHost::default(),
                &id,
                &object,
            )?);
        }
        let known_hosts = render_trusted_hosts(&hosts);

        {
            let payload = self.payload_mut()?;
            payload.connections = connections;
            payload.keychain = keychain;
            payload.settings = settings;
            // The official servers are preserved: they do not live in the log.
            let mut servers: Vec<AuthServer> = payload
                .auth_servers
                .iter()
                .filter(|item| item.from_remote)
                .cloned()
                .collect();
            servers.extend(local_servers);
            payload.auth_servers = servers;
            ensure_default_server(&mut payload.auth_servers);
        }

        self.write_notes_store(&NotesBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            notes,
        })?;
        self.write_site_logins_store(&SiteLoginsBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            logins,
        })?;
        self.write_passkeys_store(&PasskeysBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            passkeys,
        })?;
        self.write_groups_store(&GroupsBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            groups,
            places,
        })?;
        self.write_connection_options_store(&ConnectionOptionsPayload {
            version: crate::libs::models::CONNECTION_OPTIONS_VERSION,
            options: connection_options,
        })?;
        self.write_known_hosts_store(&known_hosts)?;
        self.write_known_hosts_file(&known_hosts)?;
        self.persist()
    }

    /// Batches not yet sent, in the order they were generated.
    pub fn pending_batches(&self, session: &SyncSession) -> Result<Vec<MutationBatch>> {
        self.authorize(session)?;
        Ok(self.read_mutation_store()?.pending)
    }

    pub fn mutation_state_seen_file(&self, file_id: &str) -> Result<bool> {
        Ok(self.read_mutation_store()?.has_seen_file(file_id))
    }

    /// Registers remote files as already processed without applying them.
    ///
    /// It is for the ones that do not decrypt: without it the application would
    /// download them again on every sync, without ever being able to use them.
    pub fn quarantine_files(&mut self, session: &SyncSession, file_ids: &[String]) -> Result<()> {
        self.authorize(session)?;
        if file_ids.is_empty() {
            return Ok(());
        }
        let mut store = self.read_mutation_store()?;
        for id in file_ids {
            store.quarantine_file(id);
        }
        self.write_mutation_store(&store)
    }

    /// Confirms the upload of a batch and keeps the id of the file created on Drive.
    pub fn confirm_pushed(
        &mut self,
        session: &SyncSession,
        mutation_id: uuid::Uuid,
        file_id: &str,
    ) -> Result<()> {
        self.authorize(session)?;
        let mut store = self.read_mutation_store()?;
        store.mark_pushed(mutation_id, file_id);
        self.write_mutation_store(&store)
    }

    /// Incorporates received batches and rewrites the vault when any was new.
    pub fn ingest_remote(
        &mut self,
        session: &SyncSession,
        batches: &[(String, MutationBatch)],
        snapshots: Vec<(String, RemoteSnapshot)>,
    ) -> Result<bool> {
        self.authorize(session)?;
        let vault_id = self.vault_id();
        let mut store = self.read_mutation_store()?;
        let mut changed = false;

        // All the snapshots, merged. Reading only the most recent meant the snapshot
        // of a device that compacted in parallel was never read, and the
        // next compaction deleted it as obsolete.
        for (file_id, snapshot) in snapshots {
            if store.has_seen_file(&file_id) {
                continue;
            }
            store.adopt(&snapshot);
            store.mark_file_seen(&file_id);
            store.clear_quarantine(&file_id);
            changed = true;
        }

        for (file_id, batch) in batches {
            if store.has_seen_file(file_id) {
                continue;
            }
            changed |= store.ingest(&vault_id, batch);
            store.mark_file_seen(file_id);
            // It opened: out of quarantine. A file that was unreadable for a
            // passing reason must not carry attempts forever.
            store.clear_quarantine(file_id);
        }

        if !changed {
            self.write_mutation_store(&store)?;
            return Ok(false);
        }

        self.materialize_from_store(&store)?;
        Ok(true)
    }

    /// Open gaps: devices whose history has a hole.
    ///
    /// It blocks nothing -- the CRDT is commutative and the out-of-order batch was already
    /// applied. It is an integrity signal: if it persists, Drive stopped
    /// delivering what some device published.
    pub fn sync_gaps(&self, session: &SyncSession) -> Result<Vec<(uuid::Uuid, u64)>> {
        self.authorize(session)?;
        Ok(self
            .read_mutation_store()?
            .open_gaps()
            .into_iter()
            .collect())
    }

    /// Complete state to publish as a compaction snapshot.
    pub fn snapshot_for_compaction(&self, session: &SyncSession) -> Result<RemoteSnapshot> {
        self.authorize(session)?;
        Ok(self.read_mutation_store()?.snapshot_now())
    }

    pub fn adopt_compaction(
        &mut self,
        session: &SyncSession,
        snapshot: &RemoteSnapshot,
        file_id: &str,
    ) -> Result<()> {
        self.authorize(session)?;
        let mut store = self.read_mutation_store()?;
        store.base_snapshot = Some(snapshot.snapshot_id);
        store.mark_file_seen(file_id);
        self.write_mutation_store(&store)
    }

    /// Seeds the log with everything that already exists in the vault. Used when the
    /// device has data but never synchronized.
    pub fn seed_mutations(&mut self) -> Result<()> {
        self.capture_mutations()
    }
}

/// Builds the record on top of a default value so that missing fields — or
/// nulled by a mutation — do not prevent deserialization.
pub(super) fn record_into<T: DeserializeOwned + serde::Serialize>(
    base: T,
    id: &str,
    object: &Map<String, Value>,
) -> Result<T> {
    let mut merged = match serde_json::to_value(&base)? {
        Value::Object(map) => map,
        _ => Map::new(),
    };

    for (field, value) in object {
        if value.is_null() {
            continue;
        }
        merged.insert(field.clone(), value.clone());
    }
    if merged.contains_key("id") {
        merged.insert("id".to_string(), Value::String(id.to_string()));
    }

    serde_json::from_value(Value::Object(merged))
        .with_context(|| format!("Failed to materialize record {id}"))
}
