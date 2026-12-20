use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{EntityKind, Op, Stamp};

/// Key of a record inside the CRDT map. Text because the whole state is
/// serialized as JSON, which does not accept a composite key.
pub fn record_key(entity: EntityKind, id: &str) -> String {
    format!("{}/{}", entity.as_str(), id)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldValue {
    pub value: Value,
    pub stamp: Stamp,
}

/// A record as seen by the log: each field with the stamp of whoever wrote it
/// last, plus the removal tombstone, if any.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecordState {
    /// Largest creation stamp seen. Without it the record never existed.
    #[serde(default)]
    pub created: Option<Stamp>,
    /// Largest tombstone that some creation declared it knew about.
    #[serde(default)]
    pub acked: Option<Stamp>,
    #[serde(default)]
    pub fields: BTreeMap<String, FieldValue>,
    #[serde(default)]
    pub deleted: Option<Stamp>,
}

impl RecordState {
    /// A record exists as long as some field is newer than the tombstone.
    /// That gives "rewriting beats removal" semantics: editing a host the
    /// other device deleted brings it back, instead of losing the edit.
    /// What is alive is what was created and whose tombstone has been acknowledged by some
    /// later creation.
    ///
    /// It used to be enough for a field to be newer than the tombstone. That resurrected the
    /// record through an edit from someone who never learned of the removal -- and `to_object`
    /// discards the fields older than the tombstone, so the credential came back with the
    /// new name and an EMPTY secret. In a secrets manager that is worse
    /// than losing the edit: the user sees an entry that looks valid and is not.
    pub fn is_live(&self) -> bool {
        self.created.is_some() && self.deleted <= self.acked
    }

    /// Rebuilds the object, discarding fields older than the tombstone.
    pub fn to_object(&self) -> Map<String, Value> {
        let mut object = Map::new();
        for (name, field) in &self.fields {
            if let Some(tomb) = self.deleted {
                if field.stamp <= tomb {
                    continue;
                }
            }
            object.insert(name.clone(), field.value.clone());
        }
        object
    }
}

/// The materialized state of the log. Applying the same operations in any
/// order always leads to this same map — without that, two devices that
/// received the batches in different orders would diverge.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MutationState {
    #[serde(default)]
    pub records: BTreeMap<String, RecordState>,
}

impl MutationState {
    pub fn apply(&mut self, op: &Op) {
        let key = record_key(op.entity(), op.id());
        let record = self.records.entry(key).or_default();

        match op {
            Op::Create { stamp, over, .. } => {
                // Maximum registers: applying in any order leads to the same
                // state, which is what the CRDT requires.
                if root_is_newer(record.created, *stamp) {
                    record.created = Some(*stamp);
                }
                if let Some(tomb) = over {
                    if root_is_newer(record.acked, *tomb) {
                        record.acked = Some(*tomb);
                    }
                }
            }
            Op::Set {
                field,
                value,
                stamp,
                ..
            } => {
                let replace = record
                    .fields
                    .get(field)
                    .map(|existing| *stamp > existing.stamp)
                    .unwrap_or(true);
                if replace {
                    record.fields.insert(
                        field.clone(),
                        FieldValue {
                            value: value.clone(),
                            stamp: *stamp,
                        },
                    );
                }
            }
            Op::Delete { stamp, .. } => {
                let replace = record.deleted.map(|tomb| *stamp > tomb).unwrap_or(true);
                if replace {
                    record.deleted = Some(*stamp);
                }
            }
        }
    }

    pub fn apply_all<'a>(&mut self, ops: impl IntoIterator<Item = &'a Op>) {
        for op in ops {
            self.apply(op);
        }
    }

    /// Merges another state into this one, field by field, by the highest stamp.
    ///
    /// It is what makes adopting a snapshot safe. Replacing the state — which is
    /// what `adopt` used to do — let anyone with write access to the Drive folder
    /// roll every device back: it was enough to republish an old snapshot, with a
    /// valid cipher, under a larger name. The later batches were already in
    /// `applied_mutations` and were never reapplied, so the rollback was
    /// permanent: a rotated credential came back, a revoked host came back.
    ///
    /// With the merge, an old snapshot is harmless: all of its stamps
    /// lose to the ones already here. It also fixes divergence without an
    /// attacker, when a device applied a batch outside the `covered`.
    pub fn merge(&mut self, other: &MutationState) {
        for (key, incoming) in &other.records {
            let record = self.records.entry(key.clone()).or_default();

            for (field, value) in &incoming.fields {
                let replace = record
                    .fields
                    .get(field)
                    .map(|existing| value.stamp > existing.stamp)
                    .unwrap_or(true);
                if replace {
                    record.fields.insert(field.clone(), value.clone());
                }
            }

            // `created` and `acked` are maximum registers too: without merging them,
            // adopting a snapshot would make the record look like it was never created.
            if let Some(created) = incoming.created {
                if root_is_newer(record.created, created) {
                    record.created = Some(created);
                }
            }
            if let Some(acked) = incoming.acked {
                if root_is_newer(record.acked, acked) {
                    record.acked = Some(acked);
                }
            }

            if let Some(tomb) = incoming.deleted {
                let replace = record.deleted.map(|current| tomb > current).unwrap_or(true);
                if replace {
                    record.deleted = Some(tomb);
                }
            }
        }
    }

    /// Live records of a domain, in a stable order by id.
    /// Has there ever been a record in this domain, even if removed?
    pub fn has_any(&self, entity: EntityKind) -> bool {
        let prefix = record_key(entity, "");
        self.records.keys().any(|key| key.starts_with(&prefix))
    }

    pub fn live_records(&self, entity: EntityKind) -> Vec<(String, Map<String, Value>)> {
        let prefix = format!("{}/", entity.as_str());
        self.records
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .filter(|(_, record)| record.is_live())
            .map(|(key, record)| {
                let id = key[prefix.len()..].to_string();
                (id, record.to_object())
            })
            .collect()
    }

    /// Object of a single-instance domain, once it has been written.
    pub fn singleton(&self, entity: EntityKind) -> Option<Map<String, Value>> {
        let record = self.records.get(&record_key(entity, ""))?;
        if !record.is_live() {
            return None;
        }
        Some(record.to_object())
    }

    /// Highest stamp ever seen. Used to advance the local clock after
    /// loading a snapshot, which does not carry the batches that produced it.
    pub fn max_stamp(&self) -> Option<Stamp> {
        self.records
            .values()
            .flat_map(|record| {
                record
                    .fields
                    .values()
                    .map(|field| field.stamp)
                    .chain(record.deleted)
            })
            .max()
    }
}

/// `true` when `candidate` should replace `current` in a maximum register.
fn root_is_newer(current: Option<Stamp>, candidate: Stamp) -> bool {
    current.map(|value| candidate > value).unwrap_or(true)
}
#[cfg(test)]
mod tests {
    use super::super::hlc::Hlc;
    use super::*;
    use uuid::Uuid;

    fn stamp(wall: i64, counter: u32, device: u128) -> Stamp {
        Stamp::new(Hlc { wall, counter }, Uuid::from_u128(device))
    }

    fn set(id: &str, field: &str, value: &str, stamp: Stamp) -> Op {
        Op::Set {
            entity: EntityKind::Connection,
            id: id.to_string(),
            field: field.to_string(),
            value: Value::String(value.to_string()),
            stamp,
        }
    }

    #[test]
    fn the_newest_stamp_wins_regardless_of_arrival_order() {
        let old = set("a", "host", "antigo", stamp(1, 0, 1));
        let new = set("a", "host", "novo", stamp(2, 0, 1));

        let mut forward = MutationState::default();
        forward.apply_all([&old, &new]);
        let mut backward = MutationState::default();
        backward.apply_all([&new, &old]);

        assert_eq!(
            forward.records["connection/a"].fields["host"].value,
            Value::String("novo".into())
        );
        assert_eq!(
            forward.records["connection/a"].fields["host"].value,
            backward.records["connection/a"].fields["host"].value
        );
    }

    #[test]
    fn two_devices_editing_different_fields_do_not_overwrite_each_other() {
        let mut state = MutationState::default();
        state.apply(&set("a", "host", "srv", stamp(1, 0, 1)));
        state.apply(&set("a", "username", "root", stamp(1, 0, 2)));

        let object = state.records["connection/a"].to_object();
        assert_eq!(object["host"], Value::String("srv".into()));
        assert_eq!(object["username"], Value::String("root".into()));
    }

    #[test]
    fn a_late_write_does_not_resurrect_an_older_delete() {
        let mut state = MutationState::default();
        state.apply(&set("a", "host", "srv", stamp(1, 0, 1)));
        state.apply(&Op::Delete {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: stamp(5, 0, 1),
        });

        assert!(!state.records["connection/a"].is_live());

        // A write older than the tombstone arrives late and must not revive anything.
        state.apply(&set("a", "port", "22", stamp(3, 0, 2)));
        assert!(!state.records["connection/a"].is_live());
    }

    #[test]
    /// Editing after a removal does NOT bring the record back.
    ///
    /// It was the previous contract, and it resurrected the credential with the new name
    /// and an empty secret -- `to_object` discards the fields older than the tombstone.
    /// In a secrets manager that is worse than losing the edit.
    fn editing_after_a_delete_does_not_bring_the_record_back() {
        let mut state = MutationState::default();
        state.apply(&Op::Create {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: stamp(1, 0, 1),
            over: None,
        });
        state.apply(&Op::Delete {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: stamp(5, 0, 1),
        });
        state.apply(&set("a", "host", "srv", stamp(9, 0, 2)));

        assert!(
            !state.records["connection/a"].is_live(),
            "an edit from someone who never saw the removal must not resurrect"
        );
    }

    /// Recreating while acknowledging the tombstone brings the record back, whole.
    #[test]
    fn recreating_over_a_known_tombstone_brings_the_record_back() {
        let mut state = MutationState::default();
        let tomb = stamp(5, 0, 1);
        state.apply(&Op::Create {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: stamp(1, 0, 1),
            over: None,
        });
        state.apply(&Op::Delete {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: tomb,
        });
        state.apply(&Op::Create {
            entity: EntityKind::Connection,
            id: "a".into(),
            stamp: stamp(9, 0, 2),
            over: Some(tomb),
        });
        state.apply(&set("a", "host", "srv", stamp(10, 0, 2)));

        assert!(state.records["connection/a"].is_live());
        assert_eq!(
            state.records["connection/a"].to_object()["host"],
            Value::String("srv".into())
        );
    }

    #[test]
    fn the_device_decides_when_the_clocks_are_identical() {
        let mut state = MutationState::default();
        state.apply(&set("a", "host", "de-1", stamp(1, 0, 1)));
        state.apply(&set("a", "host", "de-2", stamp(1, 0, 2)));
        assert_eq!(
            state.records["connection/a"].fields["host"].value,
            Value::String("de-2".into())
        );
    }
}
