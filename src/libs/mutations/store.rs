use std::collections::{BTreeMap, BTreeSet};

/// How many rounds an unreadable file is tried before being given up as
/// lost. Three covers an upload caught halfway without insisting forever.
const QUARANTINE_MAX_TRIES: u32 = 3;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    diff_snapshot, DeviceHead, EntityKind, HlcClock, LogicalSnapshot, MutationBatch, MutationState,
    RemoteSnapshot, VersionVector,
};
use crate::constants::{MUTATION_LOGIN_SCHEMA_VERSION, MUTATION_SCHEMA_VERSION};

/// The device's local journal. It stays encrypted in `mutations.bin` and never goes up
/// to Drive: what travels are the batches, not this file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationStore {
    pub version: u32,
    /// Identity of this device. Generated once and never reused on
    /// another, because it is what breaks ties between equal stamps.
    pub device_id: Uuid,
    #[serde(default)]
    pub clock: HlcClock,
    #[serde(default)]
    pub state: MutationState,
    /// Batches already applied locally and not yet sent. It is what makes the
    /// application usable offline.
    #[serde(default)]
    pub pending: Vec<MutationBatch>,
    /// Drive files already processed, by id. The id is stable, so the file
    /// name can be opaque and still nobody downloads twice.
    #[serde(default)]
    pub applied_files: BTreeSet<String>,
    /// On while the vault is being rewritten from the log.
    ///
    /// A crash halfway left the vault with the remote data and the journal without, and the
    /// next capture re-emitted that data as a local edit with a new stamp,
    /// beating concurrent edits from the other devices. With the mark, the
    /// next unlock redoes the materialization before capturing anything.
    /// coisa.
    #[serde(default)]
    pub needs_materialize: bool,
    /// Files that failed to decrypt, with how many attempts they have had.
    ///
    /// They used to go into `applied_files` and were never downloaded again. But a
    /// file can be unreadable for a passing reason — a two-step upload caught
    /// halfway, for example — and marking it as seen created
    /// permanent divergence between two honest devices. After the attempt
    /// limit it is given up as lost for good.
    #[serde(default)]
    pub quarantined: BTreeMap<String, u32>,
    /// Head of its own history: `own_head.seq + 1` is the next batch.
    #[serde(default)]
    pub own_head: DeviceHead,
    /// How far the history of each OTHER device has arrived contiguously.
    #[serde(default)]
    pub heads: BTreeMap<Uuid, DeviceHead>,
    /// Batches applied beyond a gap, per device. The CRDT is commutative,
    /// so they count; they stay here only to close the gap when what
    /// was missing arrives.
    #[serde(default)]
    pub beyond: BTreeMap<Uuid, BTreeSet<u64>>,
    /// Files that I uploaded and that no snapshot has covered yet, by `seq`.
    ///
    /// It is the strongest withholding check: if one of them vanished from the listing, it
    /// is not suspicion, it is certainty — I published it myself.
    #[serde(default)]
    pub own_files: BTreeMap<u64, String>,
    /// Batches already incorporated, by id. Protects against the same batch arriving in
    /// two distinct files, which happens when an upload is repeated
    /// after the response was lost.
    #[serde(default)]
    pub applied_mutations: BTreeSet<Uuid>,
    #[serde(default)]
    pub base_snapshot: Option<Uuid>,
}

impl Default for MutationStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MutationStore {
    pub fn new() -> Self {
        Self {
            version: MUTATION_SCHEMA_VERSION,
            device_id: Uuid::new_v4(),
            clock: HlcClock::default(),
            state: MutationState::default(),
            pending: Vec::new(),
            applied_files: BTreeSet::new(),
            needs_materialize: false,
            quarantined: BTreeMap::new(),
            own_head: DeviceHead::default(),
            heads: BTreeMap::new(),
            beyond: BTreeMap::new(),
            own_files: BTreeMap::new(),
            applied_mutations: BTreeSet::new(),
            base_snapshot: None,
        }
    }

    /// Records what changed since the last call. Returns `None` when nothing
    /// changed — calling this on every vault write is cheap for that reason.
    ///
    /// The `vault_id` goes into the chaining: a batch cannot be presented
    /// as belonging to another vault.
    pub fn record_local(
        &mut self,
        vault_id: &str,
        snapshot: &LogicalSnapshot,
    ) -> Option<&MutationBatch> {
        let now = Utc::now().timestamp();
        let device = self.device_id;
        let ops = diff_snapshot(&self.state, snapshot, &mut self.clock, device, now);
        if ops.is_empty() {
            return None;
        }

        self.state.apply_all(&ops);
        let stamp = super::Stamp::new(self.clock.last(), device);
        let seq = self.own_head.seq + 1;
        let prev = self.own_head.chain;
        let seen: VersionVector = self
            .heads
            .iter()
            .map(|(device, head)| (*device, head.seq))
            .collect();

        let batch = MutationBatch::new(
            device,
            stamp,
            self.base_snapshot,
            ops,
            vault_id,
            seq,
            prev,
            seen,
        );
        self.own_head = DeviceHead {
            seq,
            chain: batch.chain,
        };
        self.applied_mutations.insert(batch.mutation_id);
        self.pending.push(batch);
        self.pending.last()
    }
    /// Incorporates a batch coming from another device. Returns `false` when it
    /// was already known.
    pub fn ingest(&mut self, vault_id: &str, batch: &MutationBatch) -> bool {
        if !self.applied_mutations.insert(batch.mutation_id) {
            return false;
        }
        // Batches in the v1 format carry chaining. A `chain` that does not check out
        // means a forked history -- the same `device_id` producing two
        // sequences, which happens if someone copies the vault directory.
        // Applying it anyway would keep convergence, but recording the refusal
        // is more honest than pretending everything is fine.
        if batch.seq > 0 && batch.chain != batch.expected_chain(vault_id) {
            return false;
        }
        // Advancing the clock before applying is what gives causality: a local
        // edit made after this necessarily ends up ahead.
        self.clock.observe(batch.stamp.hlc, Utc::now().timestamp());
        self.state.apply_all(&batch.ops);
        self.record_arrival(batch);
        true
    }

    /// Advances the author device's head, keeping out of order whatever arrived
    /// ahead of time.
    fn record_arrival(&mut self, batch: &MutationBatch) {
        if batch.seq == 0 {
            return;
        }
        let head = self.heads.entry(batch.device_id).or_default();
        if batch.seq == head.seq + 1 {
            *head = DeviceHead {
                seq: batch.seq,
                chain: batch.chain,
            };
            // Absorbs what had arrived ahead of time and has now become contiguous.
            if let Some(ahead) = self.beyond.get_mut(&batch.device_id) {
                while ahead.remove(&(head.seq + 1)) {
                    head.seq += 1;
                }
                if ahead.is_empty() {
                    self.beyond.remove(&batch.device_id);
                }
            }
        } else if batch.seq > head.seq + 1 {
            self.beyond
                .entry(batch.device_id)
                .or_default()
                .insert(batch.seq);
        }
    }

    /// Adopts a remote snapshot by MERGING, never replacing.
    ///
    /// See `MutationState::merge`: replacing was what allowed rolling the
    /// whole vault back by republishing an old snapshot.
    pub fn adopt(&mut self, snapshot: &RemoteSnapshot) {
        self.state.merge(&snapshot.state);
        // The base only moves forward: adopting an older snapshot must not make the
        // device forget the base it already had.
        let newer = match self.base_snapshot {
            None => true,
            // UUIDv7 keeps the timestamp in the most significant bits, so
            // comparing numerically orders by time. A tie within the same
            // millisecond falls to the random bits, which is arbitrary but
            // deterministic.
            Some(current) => snapshot.snapshot_id.as_u128() >= current.as_u128(),
        };
        if newer {
            self.base_snapshot = Some(snapshot.snapshot_id);
        }
        self.applied_mutations.extend(snapshot.covered.iter());
        if let Some(stamp) = self.state.max_stamp() {
            self.clock.observe(stamp.hlc, Utc::now().timestamp());
        }
        // Local batches not yet sent remain valid: they have their own stamp
        // and the LWW reconciles them against the snapshot.
        let pending = std::mem::take(&mut self.pending);
        for batch in &pending {
            self.state.apply_all(&batch.ops);
        }
        self.pending = pending;
    }

    /// Marks a batch as sent, keeping the id of the file created on Drive
    /// so the next read does not download it back.
    pub fn mark_pushed(&mut self, mutation_id: Uuid, file_id: &str) {
        self.applied_files.insert(file_id.to_string());
        self.pending
            .retain(|batch| batch.mutation_id != mutation_id);
    }

    pub fn mark_file_seen(&mut self, file_id: &str) {
        self.applied_files.insert(file_id.to_string());
    }

    pub fn has_seen_file(&self, file_id: &str) -> bool {
        self.applied_files.contains(file_id)
            || self
                .quarantined
                .get(file_id)
                .map(|tries| *tries >= QUARANTINE_MAX_TRIES)
                .unwrap_or(false)
    }

    /// Records that a file failed to decrypt. It is tried again up to the limit.
    pub fn quarantine_file(&mut self, file_id: &str) {
        let tries = self.quarantined.entry(file_id.to_string()).or_insert(0);
        *tries = tries.saturating_add(1);
    }

    /// Takes it out of quarantine: the file finally opened.
    pub fn clear_quarantine(&mut self, file_id: &str) {
        self.quarantined.remove(file_id);
    }

    pub fn snapshot_now(&self) -> RemoteSnapshot {
        // The lowest version that knows what is here: without the new domains, the
        // previous application can still read it.
        let newer = [
            EntityKind::Passkey,
            EntityKind::Group,
            EntityKind::Placement,
        ];
        let schema_version = newer
            .into_iter()
            .filter(|kind| self.state.has_any(*kind))
            .map(EntityKind::schema_version)
            .fold(MUTATION_LOGIN_SCHEMA_VERSION, u32::max);
        RemoteSnapshot {
            schema_version,
            snapshot_id: Uuid::now_v7(),
            device_id: self.device_id,
            created_at: Utc::now().timestamp(),
            state: self.state.clone(),
            covered: self.applied_mutations.iter().copied().collect(),
            frontier: self.frontier(),
        }
    }

    /// How far each device's history is summarized in this state.
    ///
    /// It summarizes `covered`, which grows without limit: one number per device is enough
    /// to say whether a gap is already covered.
    pub fn frontier(&self) -> BTreeMap<Uuid, DeviceHead> {
        let mut frontier = self.heads.clone();
        frontier.insert(self.device_id, self.own_head);
        frontier
    }

    /// Open gaps: devices whose history has a hole or a withheld tail.
    ///
    /// The CRDT is commutative, so an out-of-order batch applies right away and goes
    /// to `beyond`. The gap blocks nothing: it is an integrity signal, to
    /// warn that Drive stopped delivering.
    pub fn open_gaps(&self) -> BTreeMap<Uuid, u64> {
        let mut gaps = BTreeMap::new();
        for (device, pending) in &self.beyond {
            if pending.is_empty() {
                continue;
            }
            let head = self.heads.get(device).map(|h| h.seq).unwrap_or(0);
            gaps.insert(*device, head + 1);
        }
        gaps
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
