//! Tests of the mutation journal: convergence, rollback and integrity of the
//! batch chain.

use super::*;
use crate::libs::mutations::EntityKind;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
struct Host {
    id: String,
    name: String,
}

fn snapshot_of(names: &[(&str, &str)]) -> LogicalSnapshot {
    let mut snapshot = LogicalSnapshot::new(vec![EntityKind::Connection]);
    for (id, name) in names {
        let host = Host {
            id: (*id).to_string(),
            name: (*name).to_string(),
        };
        snapshot.insert(EntityKind::Connection, id, &host).unwrap();
    }
    snapshot
}

#[test]
fn a_second_identical_save_queues_nothing() {
    let mut store = MutationStore::new();
    let snapshot = snapshot_of(&[("a", "srv")]);
    assert!(store.record_local("cofre-de-teste", &snapshot).is_some());
    assert!(store.record_local("cofre-de-teste", &snapshot).is_none());
    assert_eq!(store.pending.len(), 1);
}

#[test]
fn the_same_batch_is_never_applied_twice() {
    let mut source = MutationStore::new();
    source.record_local("cofre-de-teste", &snapshot_of(&[("a", "srv")]));
    let batch = source.pending[0].clone();

    let mut target = MutationStore::new();
    assert!(target.ingest("cofre-de-teste", &batch));
    assert!(!target.ingest("cofre-de-teste", &batch));
}

#[test]
fn two_devices_converge_regardless_of_exchange_order() {
    let mut left = MutationStore::new();
    let mut right = MutationStore::new();

    left.record_local("cofre-de-teste", &snapshot_of(&[("a", "esquerda")]));
    right.record_local("cofre-de-teste", &snapshot_of(&[("b", "direita")]));

    let from_left = left.pending.clone();
    let from_right = right.pending.clone();

    for batch in &from_right {
        left.ingest("cofre-de-teste", batch);
    }
    for batch in from_left.iter().rev() {
        right.ingest("cofre-de-teste", batch);
    }

    let mut left_ids: Vec<String> = left
        .state
        .live_records(EntityKind::Connection)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut right_ids: Vec<String> = right
        .state
        .live_records(EntityKind::Connection)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    left_ids.sort();
    right_ids.sort();

    assert_eq!(left_ids, vec!["a".to_string(), "b".to_string()]);
    assert_eq!(left_ids, right_ids);
}

#[test]
fn adopting_a_snapshot_keeps_local_work_that_was_never_sent() {
    let mut source = MutationStore::new();
    source.record_local("cofre-de-teste", &snapshot_of(&[("a", "do-snapshot")]));
    let snapshot = source.snapshot_now();

    let mut target = MutationStore::new();
    target.record_local("cofre-de-teste", &snapshot_of(&[("b", "local")]));
    target.adopt(&snapshot);

    let ids: Vec<String> = target
        .state
        .live_records(EntityKind::Connection)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(ids.contains(&"a".to_string()));
    assert!(ids.contains(&"b".to_string()));
    assert_eq!(target.pending.len(), 1);
}
/// Republishing an old snapshot must not roll the device back.
///
/// It was the most serious attack on the Drive side: whoever writes to the folder
/// resent an earlier snapshot, with a valid cipher, under a larger name.
/// Since `adopt` replaced the state and the later batches were already in
/// `applied_mutations`, the rollback was permanent on every device.
#[test]
fn an_old_snapshot_cannot_roll_the_device_back() {
    let mut store = MutationStore::new();

    // Old state, published as a snapshot.
    store.record_local("cofre-de-teste", &snapshot_of(&[("a", "valor-antigo")]));
    let old_snapshot = store.snapshot_now();

    // The credential is rotated and a new host appears after it.
    store.record_local(
        "cofre-de-teste",
        &snapshot_of(&[("a", "valor-rotacionado"), ("b", "host-novo")]),
    );

    // These batches ARE SENT: they leave the queue and exist only in
    // `applied_mutations`. That is what made the rollback permanent, because
    // `adopt` reapplies the local queue but never the batches already applied.
    let pushed: Vec<_> = store
        .pending
        .iter()
        .map(|batch| batch.mutation_id)
        .collect();
    for (index, mutation_id) in pushed.into_iter().enumerate() {
        store.mark_pushed(mutation_id, &format!("file-{index}"));
    }
    assert!(store.pending.is_empty(), "the queue must be empty");

    // The attacker resends the old snapshot.
    store.adopt(&old_snapshot);

    let records = store.state.live_records(EntityKind::Connection);
    let by_id: std::collections::BTreeMap<String, _> = records.into_iter().collect();

    assert_eq!(
        by_id.get("a").and_then(|fields| fields.get("name")),
        Some(&serde_json::json!("valor-rotacionado")),
        "the old snapshot reverted the rotated credential"
    );
    assert!(
        by_id.contains_key("b"),
        "the old snapshot erased the host created after it"
    );
}

/// Adopting an old snapshot must not move the compaction base backwards.
#[test]
fn adopting_an_older_snapshot_keeps_the_newer_base() {
    let mut store = MutationStore::new();
    store.record_local("cofre-de-teste", &snapshot_of(&[("a", "um")]));
    let older = store.snapshot_now();

    store.record_local("cofre-de-teste", &snapshot_of(&[("a", "dois")]));
    let newer = store.snapshot_now();

    store.adopt(&newer);
    let base_after_newer = store.base_snapshot;
    store.adopt(&older);

    assert_eq!(
        store.base_snapshot, base_after_newer,
        "the base moved back on adopting an older snapshot"
    );
}
/// An unreadable file is tried again up to the limit, and only then is
/// given up as lost.
///
/// Marking it as seen on the first failure created permanent divergence
/// between two honest devices: it was enough for one of them to catch an upload
/// halfway and download zero bytes.
#[test]
fn a_quarantined_file_is_retried_before_being_given_up() {
    let mut store = MutationStore::new();

    store.quarantine_file("arquivo-a");
    assert!(
        !store.has_seen_file("arquivo-a"),
        "1st failure does not give up"
    );
    store.quarantine_file("arquivo-a");
    assert!(
        !store.has_seen_file("arquivo-a"),
        "2nd failure does not give up"
    );
    store.quarantine_file("arquivo-a");
    assert!(
        store.has_seen_file("arquivo-a"),
        "after the limit the file is given up as lost"
    );
}

/// Finally opening resets the attempts.
#[test]
fn opening_a_quarantined_file_clears_it() {
    let mut store = MutationStore::new();
    store.quarantine_file("arquivo-b");
    store.quarantine_file("arquivo-b");
    store.clear_quarantine("arquivo-b");

    store.quarantine_file("arquivo-b");
    assert!(
        !store.has_seen_file("arquivo-b"),
        "the old attempts must not count after opening"
    );
}
/// A batch withheld by Drive leaves a visible gap.
///
/// Without the per-device numbering, losing the middle batch was indistinguishable
/// from convergence: the CRDT applies what arrived and has no way to know
/// something was missing.
#[test]
fn a_withheld_batch_leaves_a_visible_gap() {
    let mut source = MutationStore::new();
    source.record_local("cofre-x", &snapshot_of(&[("a", "um")]));
    source.record_local("cofre-x", &snapshot_of(&[("a", "um"), ("b", "dois")]));
    source.record_local(
        "cofre-x",
        &snapshot_of(&[("a", "um"), ("b", "dois"), ("c", "tres")]),
    );
    let batches = source.pending.clone();
    assert_eq!(batches.len(), 3);

    // Drive delivers 1 and 3, withholding 2.
    let mut target = MutationStore::new();
    assert!(target.ingest("cofre-x", &batches[0]));
    assert!(target.ingest("cofre-x", &batches[2]));

    let gaps = target.open_gaps();
    assert_eq!(
        gaps.get(&source.device_id),
        Some(&2),
        "the gap at batch 2 must be detected"
    );

    // The late batch arrives: the gap closes.
    assert!(target.ingest("cofre-x", &batches[1]));
    assert!(
        target.open_gaps().is_empty(),
        "the gap must close when the late batch arrives"
    );
}

/// A forked history is refused: the same device_id with another chain.
#[test]
fn a_forked_history_is_refused() {
    let mut source = MutationStore::new();
    source.record_local("cofre-x", &snapshot_of(&[("a", "um")]));
    let mut forged = source.pending[0].clone();
    forged.chain = [9u8; 32];

    let mut target = MutationStore::new();
    assert!(
        !target.ingest("cofre-x", &forged),
        "a batch with invalid chaining must not be applied"
    );
}

/// A batch cannot be presented as belonging to another vault.
#[test]
fn a_batch_does_not_verify_under_another_vault() {
    let mut source = MutationStore::new();
    source.record_local("cofre-x", &snapshot_of(&[("a", "um")]));
    let batch = source.pending[0].clone();

    let mut target = MutationStore::new();
    assert!(!target.ingest("cofre-y", &batch));
}
