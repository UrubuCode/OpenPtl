//! Mutation log: the format devices exchange with each other.
//!
//! Each local change becomes an immutable batch, identified by UUID and dated
//! by logical clock. Applying the same set of batches in any order
//! produces the same state — that property is what allows synchronizing
//! without a server to arbitrate, since Drive offers no compare-and-swap.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::constants::{
    MUTATION_BASE_SCHEMA_VERSION, MUTATION_GROUP_SCHEMA_VERSION, MUTATION_LOGIN_SCHEMA_VERSION,
    MUTATION_PASSKEY_SCHEMA_VERSION, MUTATION_SCHEMA_VERSION,
};

mod diff;
mod hlc;
mod state;
mod store;

pub use diff::{diff_snapshot, LogicalSnapshot};
pub use hlc::{HlcClock, Stamp};
pub use state::{record_key, MutationState};
pub use store::MutationStore;

/// Domains versioned by the log. The name of each variant goes into the key of
/// the records, so renaming one invalidates the history already published.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Connection,
    Keychain,
    Note,
    AuthServer,
    Settings,
    KnownHosts,
    /// One trusted host per record. `KnownHosts` used to be a single record with
    /// the whole file in one field: LWW over the whole file made an accept
    /// coming from old content undo a revocation.
    ///
    /// At the END of the enum on purpose: bincode encodes a variant by index.
    KnownHost,
    /// Site login. Whoever does not know the variant cannot read the batch, which is
    /// why it goes out with the new schema version.
    SiteLogin,
    /// Passkey. Also with its own schema version.
    Passkey,
    /// Folder of connections.
    Group,
    /// Which folder a connection is in.
    Placement,
    /// Everything about a connection that is not its address.
    ///
    /// At the END, like every variant before it: bincode encodes a variant by
    /// index, so inserting one in the middle would reinterpret every record
    /// already written.
    ConnectionOptions,
}

impl EntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntityKind::Connection => "connection",
            EntityKind::Keychain => "keychain",
            EntityKind::Note => "note",
            EntityKind::AuthServer => "auth_server",
            EntityKind::Settings => "settings",
            EntityKind::KnownHosts => "known_hosts",
            EntityKind::KnownHost => "known_host",
            EntityKind::SiteLogin => "site_login",
            EntityKind::Passkey => "passkey",
            EntityKind::Group => "group",
            EntityKind::Placement => "placement",
            EntityKind::ConnectionOptions => "connection_options",
        }
    }

    /// First schema version that knows the domain.
    pub fn schema_version(self) -> u32 {
        match self {
            EntityKind::ConnectionOptions => MUTATION_SCHEMA_VERSION,
            EntityKind::Group | EntityKind::Placement => MUTATION_GROUP_SCHEMA_VERSION,
            EntityKind::Passkey => MUTATION_PASSKEY_SCHEMA_VERSION,
            EntityKind::SiteLogin => MUTATION_LOGIN_SCHEMA_VERSION,
            _ => MUTATION_BASE_SCHEMA_VERSION,
        }
    }
}

/// An operation on a field or on a whole record.
///
/// `Set` is granular per field precisely so that two devices editing
/// different attributes of the same host do not overwrite each other. `Delete`
/// is a tombstone: really removing the record would let a late mutation
/// resurrect it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Creates (or recreates) the record, declaring the tombstone the author knew about.
    ///
    /// It is what makes resurrection causal: a removed record only comes back if
    /// whoever recreated it had already seen the removal. Without it, a device that
    /// never learned of the removal undid a revocation just by editing a field, and
    /// the record came back with the other fields empty.
    Create {
        entity: EntityKind,
        id: String,
        stamp: Stamp,
        /// Acknowledged tombstone, if there was one.
        over: Option<Stamp>,
    },
    Set {
        entity: EntityKind,
        id: String,
        field: String,
        value: serde_json::Value,
        stamp: Stamp,
    },
    Delete {
        entity: EntityKind,
        id: String,
        stamp: Stamp,
    },
}

impl Op {
    pub fn entity(&self) -> EntityKind {
        match self {
            Op::Create { entity, .. } | Op::Set { entity, .. } | Op::Delete { entity, .. } => {
                *entity
            }
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Op::Create { id, .. } | Op::Set { id, .. } | Op::Delete { id, .. } => id,
        }
    }
}

/// Head of a device's history: how far it has been contiguous.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceHead {
    pub seq: u64,
    pub chain: [u8; 32],
}

/// How far each device has been seen, by `device_id`.
pub type VersionVector = BTreeMap<Uuid, u64>;

/// A file of the log. It is immutable: its name on Drive is the `mutation_id` and
/// is never rewritten, which removes the need for any lock on the remote storage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationBatch {
    pub schema_version: u32,
    pub mutation_id: Uuid,
    pub device_id: Uuid,
    /// Position of this batch in the history of the device that created it: 1, 2, 3…
    ///
    /// It is what makes a gap detectable. The AEAD already prevents forging a
    /// batch, so the numbering is enough to notice batch 7 is missing when 6 and
    /// 8 are in the folder.
    #[serde(default)]
    pub seq: u64,
    /// `chain` of this device's previous batch; zeros for the first.
    #[serde(default)]
    pub prev: [u8; 32],
    /// Chained digest of this batch. It detects a fork: the same `device_id`
    /// producing two histories, which happens if someone copies the vault
    /// directory to another machine.
    #[serde(default)]
    pub chain: [u8; 32],
    /// What the author had already applied from the other devices when creating this
    /// batch. This is how withholding of the TAIL is detected: no later batch
    /// from the device itself reveals that the last one vanished.
    #[serde(default)]
    pub seen: VersionVector,
    /// Stamp of the batch as a whole. The operations have their own stamps; this one
    /// serves to order batches for display and to advance the clock of whoever
    /// receives it.
    pub stamp: Stamp,
    /// Snapshot the batch was generated on top of, when there was one.
    pub base_snapshot: Option<Uuid>,
    pub created_at: i64,
    pub ops: Vec<Op>,
}

impl MutationBatch {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device_id: Uuid,
        stamp: Stamp,
        base_snapshot: Option<Uuid>,
        ops: Vec<Op>,
        vault_id: &str,
        seq: u64,
        prev: [u8; 32],
        seen: VersionVector,
    ) -> Self {
        // Generated only once per batch and reused on every retry: Drive
        // does not deduplicate by name, so resending with a new id would create
        // a second file with the same content.
        let mutation_id = Uuid::now_v7();
        let created_at = chrono::Utc::now().timestamp();
        let chain = chain_of(vault_id, device_id, seq, &prev, mutation_id, &ops);

        let schema_version = ops
            .iter()
            .map(|op| op.entity().schema_version())
            .max()
            .unwrap_or(MUTATION_BASE_SCHEMA_VERSION);

        Self {
            schema_version,
            mutation_id,
            device_id,
            seq,
            prev,
            chain,
            seen,
            stamp,
            base_snapshot,
            created_at,
            ops,
        }
    }

    /// Name of the remote file. Opaque on purpose: prefixing it with the device
    /// would tell Drive how many devices exist and which one changes most.
    /// Name of the remote file: opaque and with no clock.
    ///
    /// The `mutation_id` is a UUIDv7 and carries the millisecond the edit
    /// happened LOCALLY, even offline — more than Drive's own `createdTime`
    /// would reveal. Since nothing in the code derives the id from the
    /// name, the name becomes a digest of the id: stable across retries,
    /// so as not to duplicate the file, and with nothing readable inside.
    pub fn file_name(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"openptl/v1/batch-name");
        hasher.update(self.mutation_id.as_bytes());
        let digest = hasher.finalize();

        let mut name = String::with_capacity(37);
        for byte in &digest[..16] {
            name.push_str(&format!("{:02x}", byte));
        }
        name.push_str(".bin");
        name
    }

    /// Recomputes the chaining to check what arrived.
    pub fn expected_chain(&self, vault_id: &str) -> [u8; 32] {
        chain_of(
            vault_id,
            self.device_id,
            self.seq,
            &self.prev,
            self.mutation_id,
            &self.ops,
        )
    }
}

/// Chained digest of a batch.
///
/// It includes the `vault_id` so a batch cannot be presented as belonging to
/// another vault, and the `prev` so a device's history is a verifiable
/// chain.
fn chain_of(
    vault_id: &str,
    device_id: Uuid,
    seq: u64,
    prev: &[u8; 32],
    mutation_id: Uuid,
    ops: &[Op],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"openptl/v1/chain");
    hasher.update(vault_id.as_bytes());
    hasher.update(device_id.as_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(prev);
    hasher.update(mutation_id.as_bytes());
    hasher.update(serde_json::to_vec(ops).unwrap_or_default());

    let mut out = [0u8; 32];
    out.copy_from_slice(&hasher.finalize());
    out
}

/// Complete state published periodically so the log can be pruned and
/// so a new device does not need to replay the whole history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSnapshot {
    pub schema_version: u32,
    pub snapshot_id: Uuid,
    pub device_id: Uuid,
    pub created_at: i64,
    pub state: MutationState,
    /// Batches already incorporated: whoever has the snapshot can ignore them.
    pub covered: Vec<Uuid>,
    /// How far each device's history is summarized here.
    ///
    /// It summarizes what `covered` lists item by item, and is what allows saying whether
    /// a gap is already covered without loading all the ids forever.
    #[serde(default)]
    pub frontier: BTreeMap<Uuid, DeviceHead>,
}

impl RemoteSnapshot {
    pub fn file_name(&self) -> String {
        format!(
            "{}{}.bin",
            crate::constants::REMOTE_SNAPSHOT_PREFIX,
            self.snapshot_id
        )
    }
}

/// Header of the remote vault.
///
/// It carries the KDF parameters and the wrapped master key, because without them a
/// new device does not reach the same key and would open no batch. There is
/// no separate verifier: unwrapping IS the verification, and that way the header
/// exposes nothing derived from the key to whoever has the Drive folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHeader {
    pub schema_version: u32,
    pub kdf: crate::libs::vault::KdfParams,
    pub wrapped_key: crate::libs::vault::WrappedKey,
    pub created_at: i64,
}

/// Only the schema version, to read a remote object before decoding it
/// in full.
///
/// It separates "not mine or corrupted" from "from a version I do not understand
/// yet": the second must not mark the file as lost, otherwise updating
/// the application does not make the device re-read what it left behind.
#[derive(Debug, Clone, Deserialize)]
pub struct SchemaProbe {
    pub schema_version: u32,
}
