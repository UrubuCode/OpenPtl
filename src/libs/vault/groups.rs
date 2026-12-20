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
