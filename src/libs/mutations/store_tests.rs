//! Testes do diário de mutações: convergência, rollback e integridade da
//! corrente de lotes.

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
/// Republicar um snapshot antigo nao pode reverter o aparelho.
///
/// Era o ataque mais grave do lado do Drive: quem escreve na pasta
/// reenviava um snapshot anterior, com cifra valida, sob um nome maior.
/// Como `adopt` substituia o estado e os lotes posteriores ja estavam em
/// `applied_mutations`, a reversao era permanente em todos os aparelhos.
#[test]
fn an_old_snapshot_cannot_roll_the_device_back() {
    let mut store = MutationStore::new();

    // Estado antigo, publicado como snapshot.
    store.record_local("cofre-de-teste", &snapshot_of(&[("a", "valor-antigo")]));
    let old_snapshot = store.snapshot_now();

    // A credencial e rotacionada e um host novo aparece depois dele.
    store.record_local(
        "cofre-de-teste",
        &snapshot_of(&[("a", "valor-rotacionado"), ("b", "host-novo")]),
    );

    // Esses lotes SAO ENVIADOS: saem da fila e passam a existir so em
    // `applied_mutations`. E isso que tornava a reversao permanente, porque
    // `adopt` reaplica a fila local mas nunca os lotes ja aplicados.
    let pushed: Vec<_> = store
        .pending
        .iter()
        .map(|batch| batch.mutation_id)
        .collect();
    for (index, mutation_id) in pushed.into_iter().enumerate() {
        store.mark_pushed(mutation_id, &format!("file-{index}"));
    }
    assert!(store.pending.is_empty(), "a fila precisa estar vazia");

    // O atacante reenvia o snapshot antigo.
    store.adopt(&old_snapshot);

    let records = store.state.live_records(EntityKind::Connection);
    let by_id: std::collections::BTreeMap<String, _> = records.into_iter().collect();

    assert_eq!(
        by_id.get("a").and_then(|fields| fields.get("name")),
        Some(&serde_json::json!("valor-rotacionado")),
        "o snapshot antigo reverteu a credencial rotacionada"
    );
    assert!(
        by_id.contains_key("b"),
        "o snapshot antigo apagou o host criado depois dele"
    );
}

/// Adotar um snapshot antigo nao pode recuar a base de compactacao.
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
        "a base recuou ao adotar um snapshot mais antigo"
    );
}
/// Um arquivo ilegivel volta a ser tentado ate o limite, e so entao e
/// dado como perdido.
///
/// Marca-lo como visto na primeira falha criava divergencia permanente
/// entre dois aparelhos honestos: bastava um deles flagrar um upload no
/// meio e baixar zero bytes.
#[test]
fn a_quarantined_file_is_retried_before_being_given_up() {
    let mut store = MutationStore::new();

    store.quarantine_file("arquivo-a");
    assert!(!store.has_seen_file("arquivo-a"), "1a falha nao desiste");
    store.quarantine_file("arquivo-a");
    assert!(!store.has_seen_file("arquivo-a"), "2a falha nao desiste");
    store.quarantine_file("arquivo-a");
    assert!(
        store.has_seen_file("arquivo-a"),
        "depois do limite o arquivo e dado como perdido"
    );
}

/// Abrir finalmente zera as tentativas.
#[test]
fn opening_a_quarantined_file_clears_it() {
    let mut store = MutationStore::new();
    store.quarantine_file("arquivo-b");
    store.quarantine_file("arquivo-b");
    store.clear_quarantine("arquivo-b");

    store.quarantine_file("arquivo-b");
    assert!(
        !store.has_seen_file("arquivo-b"),
        "as tentativas antigas nao podem contar depois de abrir"
    );
}
/// Um lote retido pelo Drive deixa lacuna visivel.
///
/// Sem a numeracao por aparelho, perder o lote do meio era indistinguivel
/// de convergencia: o CRDT aplica o que chegou e nao tem como saber que
/// faltou algo.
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

    // O Drive entrega o 1 e o 3, retendo o 2.
    let mut target = MutationStore::new();
    assert!(target.ingest("cofre-x", &batches[0]));
    assert!(target.ingest("cofre-x", &batches[2]));

    let gaps = target.open_gaps();
    assert_eq!(
        gaps.get(&source.device_id),
        Some(&2),
        "a lacuna no lote 2 precisa ser detectada"
    );

    // O lote atrasado chega: a lacuna fecha.
    assert!(target.ingest("cofre-x", &batches[1]));
    assert!(
        target.open_gaps().is_empty(),
        "a lacuna precisa fechar quando o lote atrasado chega"
    );
}

/// Historia bifurcada e recusada: o mesmo device_id com outra corrente.
#[test]
fn a_forked_history_is_refused() {
    let mut source = MutationStore::new();
    source.record_local("cofre-x", &snapshot_of(&[("a", "um")]));
    let mut forged = source.pending[0].clone();
    forged.chain = [9u8; 32];

    let mut target = MutationStore::new();
    assert!(
        !target.ingest("cofre-x", &forged),
        "lote com encadeamento invalido nao pode ser aplicado"
    );
}

/// Um lote nao pode ser apresentado como pertencente a outro cofre.
#[test]
fn a_batch_does_not_verify_under_another_vault() {
    let mut source = MutationStore::new();
    source.record_local("cofre-x", &snapshot_of(&[("a", "um")]));
    let batch = source.pending[0].clone();

    let mut target = MutationStore::new();
    assert!(!target.ingest("cofre-y", &batch));
}
