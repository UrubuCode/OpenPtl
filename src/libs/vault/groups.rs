//! Groups of connections, in `groups.bin`.

use super::mutations::record_into;
use super::*;
use crate::constants::GROUPS_FILE_NAME;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::models::{Group, GroupsBinPayload, Placement};
use crate::libs::mutations::{EntityKind, MutationStore};

impl VaultManager {
    pub fn group_tree(&self) -> Result<GroupTree> {
        Ok(GroupTree::new(self.read_groups_store()?))
    }

    /// Creates, renames or moves. An empty `id` creates.
    pub fn group_save(&mut self, mut group: Group) -> Result<Group> {
        let mut payload = self.read_groups_store()?;
        let tree = GroupTree::new(payload.clone());
        group.name = group.name.trim().to_string();
        if group.name.is_empty() {
            return Err(anyhow!("Give the group a name"));
        }
        // An unknown colour and icon become the default instead of an error. They come from a
        // newer device, with a bigger table; refusing the whole group
        // over a decoration would be losing what matters because of what does not
        // matter.
        group.color = crate::libs::group_style::clean_colour(&group.color);
        group.icon = crate::libs::group_style::clean_icon(&group.icon);
        if group.parent_id != ROOT && tree.get(&group.parent_id).is_none() {
            return Err(anyhow!("The destination group no longer exists"));
        }
        let twin = tree.find(&group.parent_id, &group.name);
        if twin.is_some_and(|found| found.id != group.id) {
            return Err(anyhow!("There is already a group with that name here"));
        }
        if group.id.is_empty() {
            group.id = uuid::Uuid::new_v4().to_string();
            group.created_at = Utc::now().timestamp();
            payload.groups.push(group.clone());
        } else {
            if group.parent_id != ROOT && tree.is_within(&group.parent_id, &group.id) {
                return Err(anyhow!("A group cannot fit inside itself"));
            }
            let saved = payload.groups.iter_mut().find(|item| item.id == group.id);
            let saved = saved.ok_or_else(|| anyhow!("This group no longer exists"))?;
            group.created_at = saved.created_at;
            *saved = group.clone();
        }
        self.write_groups_store(&payload)?;
        self.capture_mutations()?;
        Ok(group)
    }

    /// Only the group goes away: what is in it moves up one level.
    pub fn group_delete(&mut self, id: &str) -> Result<()> {
        let mut payload = self.read_groups_store()?;
        let tree = GroupTree::new(payload.clone());
        let parent = tree.get(id).map(|group| group.parent_id.clone());
        let parent = parent.ok_or_else(|| anyhow!("This group no longer exists"))?;
        payload.groups.retain(|group| group.id != id);
        for group in &mut payload.groups {
            if group.parent_id == id {
                group.parent_id = parent.clone();
            }
        }
        for place in &mut payload.places {
            if place.group_id == id {
                place.group_id = parent.clone();
            }
        }
        payload.places.retain(|place| place.group_id != ROOT);
        self.write_groups_store(&payload)?;
        self.capture_mutations()
    }

    /// Deletes all connections and groups, in a single batch. Keys, trusted hosts,
    /// logins and notes stay.
    pub fn connections_clear(&mut self) -> Result<()> {
        let mut folders = self.read_groups_store()?;
        folders.groups.clear();
        folders.places.clear();
        self.write_groups_store(&folders)?;
        let payload = self.payload_mut()?;
        payload.connections.clear();
        touch_local_change(payload);
        self.persist()
    }

    /// Puts the connection in a group, or at the root.
    pub fn connection_place(&mut self, connection_id: &str, group_id: &str) -> Result<()> {
        self.connections_place(&[connection_id.to_string()], group_id)
    }

    /// Several at once, in a single batch.
    pub fn connections_place(&mut self, ids: &[String], group_id: &str) -> Result<()> {
        let mut payload = self.read_groups_store()?;
        if group_id != ROOT && !payload.groups.iter().any(|group| group.id == group_id) {
            return Err(anyhow!("The destination group no longer exists"));
        }
        let before = payload.places.clone();
        payload.places.retain(|place| !ids.contains(&place.id));
        if group_id != ROOT {
            let ids: std::collections::BTreeSet<_> = ids.iter().collect();
            payload.places.extend(ids.into_iter().map(|id| Placement {
                id: id.clone(),
                group_id: group_id.into(),
            }));
        }
        if payload.places == before {
            return Ok(());
        }
        self.write_groups_store(&payload)?;
        self.capture_mutations()
    }

    /// The group at this path, creating what is missing. Empty is the root.
    pub fn group_at(&mut self, path: &[String]) -> Result<String> {
        let mut parent = ROOT.to_string();
        for name in path {
            let known = self.group_tree()?.find(&parent, name).map(|g| g.id.clone());
            parent = match known {
                Some(id) => id,
                None => {
                    let group = Group {
                        name: name.clone(),
                        parent_id: parent,
                        ..Group::default()
                    };
                    self.group_save(group)?.id
                }
            };
        }
        Ok(parent)
    }

    /// The journal has groups, but the file was never written here. The same case
    /// as `site_logins_unwritten`.
    pub(super) fn groups_unwritten(&self, store: &MutationStore) -> bool {
        let known = [EntityKind::Group, EntityKind::Placement];
        !self.groups_path().exists()
            && known
                .iter()
                .any(|kind| !store.state.live_records(*kind).is_empty())
    }

    fn groups_path(&self) -> PathBuf {
        self.storage_root.join(GROUPS_FILE_NAME)
    }

    pub(super) fn read_groups_store(&self) -> Result<GroupsBinPayload> {
        self.assert_unlocked()?;
        let path = self.groups_path();
        if !path.exists() {
            return Ok(GroupsBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                ..GroupsBinPayload::default()
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        let decoded = decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(GROUPS_FILE_NAME, ""),
            GROUPS_FILE_NAME,
        );
        match decoded {
            Ok(payload) => Ok(payload),
            // Written by a version that did not know `color` and `icon`.
            //
            // `groups.bin` is positional, so one more field makes it
            // unreadable — but it is a cache: the mutation journal keeps each
            // group field by field, in JSON, and this file is born from it.
            // Rebuilding returns the truth; it is not a patch.
            //
            // Returning empty here is what would be the disaster: `logical_snapshot`
            // would read zero groups, `record_local` would emit the deletion of all
            // of them, and the organization would vanish on the other devices too.
            Err(_) => self.groups_from_log(),
        }
    }

    /// The groups as the journal knows them.
    fn groups_from_log(&self) -> Result<GroupsBinPayload> {
        let state = self.read_mutation_store()?.state;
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
        Ok(GroupsBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            groups,
            places,
        })
    }

    pub(super) fn write_groups_store(&self, payload: &GroupsBinPayload) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(GROUPS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.groups_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::constants::{MUTATION_BASE_SCHEMA_VERSION, MUTATION_GROUP_SCHEMA_VERSION};
    use tempfile::{tempdir, TempDir};

    const PASSWORD: &str = "senha-mestra-longa";

    fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        (dir, vault)
    }

    fn group(name: &str, parent: &str) -> Group {
        Group {
            name: name.into(),
            parent_id: parent.into(),
            ..Group::default()
        }
    }

    fn host(vault: &mut VaultManager, name: &str) -> String {
        let profile = ConnectionProfile {
            name: name.into(),
            host: "10.0.0.1".into(),
            ..ConnectionProfile::default()
        };
        vault.connection_save(profile).expect("connection").id
    }

    fn deliver(from: &VaultManager, to: &mut VaultManager) {
        let session = from.begin_sync().expect("session");
        let batches: Vec<_> = from
            .pending_batches(&session)
            .expect("batches")
            .into_iter()
            .map(|batch| (batch.mutation_id.to_string(), batch))
            .collect();
        let session = to.begin_sync().expect("session");
        to.ingest_remote(&session, &batches, Vec::new())
            .expect("receive");
    }

    #[test]
    fn folders_are_made_moved_and_protected_from_nonsense() {
        let (_dir, mut vault) = open_vault();
        let clients = vault.group_save(group(" Clientes ", ROOT)).expect("create");
        assert_eq!(clients.name, "Clientes");
        let shop = vault
            .group_save(group("Loja", &clients.id))
            .expect("create");
        assert!(
            vault.group_save(group("clientes", ROOT)).is_err(),
            "repetida"
        );
        assert!(vault.group_save(group("Clientes", &clients.id)).is_ok());
        assert!(vault.group_save(group("  ", ROOT)).is_err());
        assert!(vault.group_save(group("X", "sumiu")).is_err());

        let mut inside = clients.clone();
        inside.parent_id = shop.id.clone();
        assert!(vault.group_save(inside).is_err(), "inside itself");
        let mut moved = shop.clone();
        (moved.name, moved.parent_id) = ("Lojas".into(), ROOT.into());
        vault.group_save(moved).expect("move and rename");
        assert_eq!(vault.group_tree().expect("read").label(&shop.id), "Lojas");
    }

    #[test]
    fn deleting_a_folder_never_deletes_what_is_in_it() {
        let (_dir, mut vault) = open_vault();
        let top = vault
            .group_save(group("Clientes", ROOT))
            .expect("create")
            .id;
        let middle = vault.group_save(group("Marke", &top)).expect("create").id;
        let deep = vault
            .group_save(group("Testes", &middle))
            .expect("create")
            .id;
        let id = host(&mut vault, "Servidor");
        vault.connection_place(&id, &middle).expect("store");
        assert!(vault.connection_place(&id, "sumiu").is_err());

        vault.group_delete(&middle).expect("delete");
        let tree = vault.group_tree().expect("read");
        assert_eq!(tree.group_of(&id), top);
        assert_eq!(tree.label(&deep), "Clientes / Testes");
        vault.group_delete(&top).expect("delete");
        assert_eq!(vault.group_tree().expect("read").group_of(&id), ROOT);
        assert_eq!(vault.connections_list().expect("list").len(), 1);

        // Once the connection is deleted, its place goes with it.
        vault.connection_place(&id, &deep).expect("store");
        vault.connection_delete(&id).expect("delete");
        assert!(vault.read_groups_store().expect("read").places.is_empty());
    }

    #[test]
    fn clearing_takes_connections_and_folders_and_nothing_else() {
        let (_a, mut first) = open_vault();
        let (_b, mut second) = open_vault();
        let folder = first
            .group_save(group("Clientes", ROOT))
            .expect("create")
            .id;
        let id = host(&mut first, "Servidor");
        first.connection_place(&id, &folder).expect("store");
        let key = KeychainEntry {
            name: "Chave".into(),
            private_key: Some("segredo".into()),
            ..KeychainEntry::default()
        };
        first.keychain_save(key).expect("key");
        deliver(&first, &mut second);
        assert_eq!(second.connections_list().expect("list").len(), 1);

        first.connections_clear().expect("clear");
        first.lock();
        assert!(first.connections_clear().is_err(), "locked");
        first.unlock(PASSWORD.into()).expect("open");
        deliver(&first, &mut second);
        for vault in [&first, &second] {
            assert!(vault.connections_list().expect("list").is_empty());
            assert!(vault.group_tree().expect("read").all().is_empty());
            assert_eq!(vault.keychain_list().expect("keys").len(), 1);
        }
    }

    #[test]
    fn folders_survive_locking_travel_and_are_rebuilt() {
        let (_a, mut first) = open_vault();
        let (dir, mut second) = open_vault();
        let folder = first
            .group_save(group("Clientes", ROOT))
            .expect("create")
            .id;
        let id = host(&mut first, "Servidor");
        first.connection_place(&id, &folder).expect("store");
        first.persist().expect("the cleanup does not take the file");
        first.lock();
        assert!(first.group_tree().is_err());
        first.unlock(PASSWORD.into()).expect("open");

        deliver(&first, &mut second);
        let label = |vault: &VaultManager| {
            let tree = vault.group_tree().expect("read");
            tree.label(tree.group_of(&id))
        };
        assert_eq!(label(&second), "Clientes");
        // Freshly updated device: the journal has it, the file does not.
        fs::remove_file(dir.path().join("cofre").join(GROUPS_FILE_NAME)).expect("erase");
        host(&mut second, "Outro");
        assert_eq!(label(&second), "Clientes");
    }

    /// Only whoever uses groups requires the newer application on the other
    /// devices, and a folder asks for the version FOLDERS need, never the
    /// newest one this build knows: raising it for a domain the batch does
    /// not carry would stop another device from syncing for nothing.
    #[test]
    fn only_folders_ask_for_the_folder_schema() {
        let (_dir, mut vault) = open_vault();
        host(&mut vault, "Servidor");
        let session = vault.begin_sync().expect("session");
        let versions = |vault: &VaultManager| -> Vec<u32> {
            let batches = vault.pending_batches(&session).expect("batches");
            batches.iter().map(|batch| batch.schema_version).collect()
        };
        let before = versions(&vault);
        assert!(before.iter().all(|v| *v == MUTATION_BASE_SCHEMA_VERSION));
        let snapshot = |vault: &VaultManager| {
            let taken = vault.snapshot_for_compaction(&session).expect("snapshot");
            taken.schema_version
        };
        assert!(snapshot(&vault) < MUTATION_GROUP_SCHEMA_VERSION);
        vault.group_save(group("Clientes", ROOT)).expect("create");
        assert_eq!(
            versions(&vault).last(),
            Some(&MUTATION_GROUP_SCHEMA_VERSION)
        );
        assert_eq!(snapshot(&vault), MUTATION_GROUP_SCHEMA_VERSION);
    }

    /// How version 1 wrote a group: four fields, with no colour or icon.
    #[derive(serde::Serialize)]
    struct GroupV1 {
        id: String,
        name: String,
        parent_id: String,
        created_at: i64,
    }

    #[derive(serde::Serialize)]
    struct PayloadV1 {
        version: u32,
        groups: Vec<GroupV1>,
        places: Vec<Placement>,
    }

    /// The version 1 bytes no longer open, and that is expected: `color` and
    /// `icon` entered `Group`, and the format is positional. What makes that
    /// acceptable here — and not in `ConnectionProfile` — is that `groups.bin`
    /// is born from the journal; the next test proves nothing is lost. If one day
    /// this file stops being derived, a new field becomes forbidden again.
    #[test]
    fn the_first_format_no_longer_decodes() {
        let bytes = b"\x01\x01\x01a\x01b\x01c\x02\x01\x01d\x01e";
        assert!(
            decode_bin::<GroupsBinPayload>(bytes, "v1").is_err(),
            "se isto passar, a struct voltou a caber no formato antigo e o \
             caminho de reconstrucao nunca mais sera exercitado",
        );
    }

    /// Updating the program must not cost anyone their organization.
    #[test]
    fn a_file_from_the_previous_format_is_rebuilt_from_the_log() {
        let (dir, mut vault) = open_vault();
        let top = vault
            .group_save(group("Clientes", ROOT))
            .expect("create")
            .id;
        let id = host(&mut vault, "Servidor");
        vault.connection_place(&id, &top).expect("store");

        // Puts in the place of `groups.bin` what the previous version would have written.
        let old = PayloadV1 {
            version: 1,
            groups: vec![GroupV1 {
                id: top.clone(),
                name: "Clientes".into(),
                parent_id: ROOT.into(),
                created_at: 1,
            }],
            places: vec![Placement {
                id: id.clone(),
                group_id: top.clone(),
            }],
        };
        let key = vault.local_file_key().expect("key");
        let encrypted = encrypt_bin_payload(
            &old,
            &key,
            &vault.aad_for(GROUPS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )
        .expect("encrypt");
        let path = dir.path().join("cofre").join(GROUPS_FILE_NAME);
        write_bin_file(&path, &encrypted).expect("write");

        // The file does not decode, and still nothing vanished.
        let tree = vault.group_tree().expect("read");
        assert_eq!(tree.all().len(), 1, "the group must survive");
        assert_eq!(tree.group_of(&id), top, "the connection stays in the group");

        // And the next write leaves the file in the new format.
        vault
            .group_save(group("Testes", ROOT))
            .expect("create afterwards");
        let read = vault.read_groups_store().expect("reread");
        assert_eq!(read.groups.len(), 2);
    }

    /// An unknown decoration does not bring the group down.
    #[test]
    fn an_unknown_colour_falls_back_to_the_default() {
        let (_dir, mut vault) = open_vault();
        let saved = vault
            .group_save(Group {
                name: "Clientes".into(),
                color: "fucsia-neon".into(),
                icon: "chip".into(),
                ..Group::default()
            })
            .expect("create");
        assert_eq!(saved.color, "", "the unknown one becomes the default");
        assert_eq!(saved.icon, "chip", "the known one stays");
    }

    /// Colour and icon travel to the other devices.
    #[test]
    fn the_style_travels_in_the_log() {
        let (_a, mut first) = open_vault();
        let (_b, mut second) = open_vault();
        first
            .group_save(Group {
                name: "Clientes".into(),
                color: "roxo".into(),
                icon: "chip".into(),
                ..Group::default()
            })
            .expect("create");
        deliver(&first, &mut second);
        let tree = second.group_tree().expect("read");
        let arrived = tree.all().first().cloned().expect("arrived");
        assert_eq!(arrived.color, "roxo");
        assert_eq!(arrived.icon, "chip");
    }
}
