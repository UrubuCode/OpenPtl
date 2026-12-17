//! A rodada de sincronização sobre um armazenamento em memória, sem rede.
//!
//! Cada `Device` é um diário de mutações com a mesma sequência que a fachada
//! executa: ler, aplicar, enviar e, quando pedido, compactar.

use std::collections::BTreeSet;

use super::memory::MemoryStore;
use super::steps;
use super::store::RemoteStore;
use super::Reporter;
use crate::constants::{MUTATION_SCHEMA_VERSION, REMOTE_HEADER_PREFIX, REMOTE_SNAPSHOT_PREFIX};
use crate::libs::cancel::CancelToken;
use crate::libs::mutations::{EntityKind, LogicalSnapshot, MutationStore, RemoteHeader};
use crate::libs::vault::{
    encrypt_remote_blob, remote_aad, KdfParams, RemoteObjectKind, WrappedKey,
};

const VAULT: &str = "0198f3a0-0000-7000-8000-000000000001";
const KEY: [u8; 32] = [7; 32];
const OTHER_KEY: [u8; 32] = [9; 32];

fn header(marker: u8) -> RemoteHeader {
    RemoteHeader {
        schema_version: MUTATION_SCHEMA_VERSION,
        kdf: KdfParams::recommended([1; 16]),
        wrapped_key: WrappedKey {
            nonce: [2; 24],
            ciphertext: vec![marker; 48],
        },
        created_at: 0,
    }
}

struct Device {
    log: MutationStore,
    cancel: CancelToken,
    reporter: Reporter,
}

impl Device {
    fn new() -> Self {
        Self {
            log: MutationStore::new(),
            cancel: CancelToken::new(),
            reporter: Reporter::new(),
        }
    }

    /// Hosts vivos neste aparelho, como pares `(id, nome)` ordenados.
    fn hosts(&self) -> Vec<(String, String)> {
        let mut hosts: Vec<(String, String)> = self
            .log
            .state
            .live_records(EntityKind::Connection)
            .into_iter()
            .map(|(id, fields)| {
                let name = fields
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                (id, name)
            })
            .collect();
        hosts.sort();
        hosts
    }

    /// Grava um host por cima do que o aparelho já tem.
    fn save(&mut self, id: &str, name: &str) {
        let mut hosts = self.hosts();
        hosts.retain(|(existing, _)| existing != id);
        hosts.push((id.to_string(), name.to_string()));

        let mut snapshot = LogicalSnapshot::new(vec![EntityKind::Connection]);
        for (id, name) in &hosts {
            snapshot
                .insert(
                    EntityKind::Connection,
                    id,
                    &serde_json::json!({ "name": name }),
                )
                .expect("registro");
        }
        self.log.record_local(VAULT, &snapshot);
    }

    async fn pull(&mut self, store: &dyn RemoteStore) -> anyhow::Result<steps::RemoteFetch> {
        let seen = self.log.applied_files.clone();
        let fetch =
            steps::fetch_remote(store, &self.reporter, &KEY, VAULT, &self.cancel, &seen).await?;
        for (file_id, snapshot) in &fetch.snapshots {
            self.log.adopt(snapshot);
            self.log.mark_file_seen(file_id);
        }
        for (file_id, batch) in &fetch.batches {
            self.log.ingest(VAULT, batch);
            self.log.mark_file_seen(file_id);
        }
        for file_id in &fetch.unreadable {
            self.log.quarantine_file(file_id);
        }
        Ok(fetch)
    }

    async fn push(&mut self, store: &dyn RemoteStore) -> anyhow::Result<()> {
        let folder = steps::prepare_push(store, VAULT, &header(1)).await?;
        for batch in self.log.pending.clone() {
            let file_id =
                steps::push_batch(store, &folder, &KEY, VAULT, &self.cancel, &batch).await?;
            self.log.mark_pushed(batch.mutation_id, &file_id);
        }
        Ok(())
    }

    async fn round(&mut self, store: &dyn RemoteStore) {
        self.pull(store).await.expect("leitura");
        self.push(store).await.expect("envio");
    }

    async fn compact(&mut self, store: &dyn RemoteStore) -> anyhow::Result<()> {
        let snapshot = self.log.snapshot_now();
        let absorbed = self.log.applied_files.clone();
        let file_id = steps::compact(
            store,
            &self.reporter,
            &KEY,
            VAULT,
            &self.cancel,
            &snapshot,
            &absorbed,
        )
        .await?;
        self.log.base_snapshot = Some(snapshot.snapshot_id);
        self.log.mark_file_seen(&file_id);
        Ok(())
    }
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .collect()
}

fn count_with_prefix(store: &MemoryStore, prefix: &str) -> usize {
    store
        .names(VAULT)
        .iter()
        .filter(|name| name.starts_with(prefix))
        .count()
}

#[tokio::test]
async fn reading_a_vault_that_was_never_sent_creates_nothing() {
    let store = MemoryStore::new();
    let mut device = Device::new();

    let fetch = device.pull(&store).await.expect("leitura");

    assert!(fetch.batches.is_empty() && fetch.snapshots.is_empty());
    assert!(
        store.list_vaults().await.expect("cofres").is_empty(),
        "ler nao pode criar a pasta do cofre"
    );
}

#[tokio::test]
async fn what_one_device_sends_the_other_reads() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    let mut second = Device::new();

    first.save("a", "servidor");
    first.round(&store).await;
    second.round(&store).await;

    assert!(first.log.pending.is_empty(), "o lote enviado sai da fila");
    assert_eq!(second.hosts(), pairs(&[("a", "servidor")]));
    assert_eq!(
        store.list_vaults().await.expect("cofres"),
        vec![VAULT.to_string()]
    );
}

#[tokio::test]
async fn two_devices_converge_through_the_store() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    let mut second = Device::new();

    first.save("a", "esquerda");
    second.save("b", "direita");
    first.round(&store).await;
    second.round(&store).await;
    first.round(&store).await;

    let expected = pairs(&[("a", "esquerda"), ("b", "direita")]);
    assert_eq!(first.hosts(), expected);
    assert_eq!(second.hosts(), expected);
}

#[tokio::test]
async fn nothing_is_downloaded_twice() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    let mut second = Device::new();

    first.save("a", "servidor");
    first.round(&store).await;
    second.pull(&store).await.expect("leitura");
    let after_first_read = store.downloads();

    let again = second.pull(&store).await.expect("releitura");
    let own = first.pull(&store).await.expect("leitura do autor");

    assert!(again.batches.is_empty());
    assert!(own.batches.is_empty(), "o autor nao baixa o proprio lote");
    assert_eq!(store.downloads(), after_first_read);
}

#[tokio::test]
async fn the_header_is_published_once_and_again_when_it_changes() {
    let store = MemoryStore::new();

    steps::prepare_push(&store, VAULT, &header(1))
        .await
        .expect("primeiro");
    steps::prepare_push(&store, VAULT, &header(1))
        .await
        .expect("repetido");
    assert_eq!(count_with_prefix(&store, REMOTE_HEADER_PREFIX), 1);

    // Troca de senha: o embrulho muda e um cabecalho novo e publicado, sem
    // reescrever o antigo.
    steps::prepare_push(&store, VAULT, &header(2))
        .await
        .expect("trocado");
    assert_eq!(count_with_prefix(&store, REMOTE_HEADER_PREFIX), 2);

    let probed = steps::probe(&store, VAULT)
        .await
        .expect("sondagem")
        .expect("cabecalho");
    assert_eq!(
        probed.wrapped_key.ciphertext,
        header(2).wrapped_key.ciphertext
    );
}

#[tokio::test]
async fn probing_a_missing_vault_finds_no_header() {
    let store = MemoryStore::new();
    assert!(steps::probe(&store, VAULT)
        .await
        .expect("sondagem")
        .is_none());
}

#[tokio::test]
async fn compaction_removes_only_what_this_device_absorbed() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    let mut second = Device::new();

    first.save("a", "um");
    first.round(&store).await;
    first.save("b", "dois");
    first.round(&store).await;

    // Publicado depois da ultima leitura de `first`: ele nao absorveu este.
    second.save("c", "tres");
    second.push(&store).await.expect("envio");
    let unseen = second_batch_name(&store, &first).await;

    first.compact(&store).await.expect("compactacao");

    let names = store.names(VAULT);
    assert_eq!(count_with_prefix(&store, REMOTE_SNAPSHOT_PREFIX), 1);
    assert!(
        names.contains(&unseen),
        "um lote que este aparelho nunca leu nao pode ser apagado"
    );
    let batches = names
        .iter()
        .filter(|name| super::batch_id_from_name(name).is_some())
        .count();
    assert_eq!(batches, 1, "os dois lotes absorvidos saem da pasta");
}

/// Nome do unico lote da pasta que `device` ainda nao viu.
async fn second_batch_name(store: &MemoryStore, device: &Device) -> String {
    let files = store.list(VAULT).await.expect("listagem");
    files
        .into_iter()
        .find(|file| {
            super::batch_id_from_name(&file.name).is_some() && !device.log.has_seen_file(&file.id)
        })
        .expect("lote nao visto")
        .name
}

#[tokio::test]
async fn a_new_device_recovers_from_the_snapshot_alone() {
    let store = MemoryStore::new();
    let mut first = Device::new();

    first.save("a", "um");
    first.round(&store).await;
    first.save("b", "dois");
    first.round(&store).await;
    first.compact(&store).await.expect("compactacao");

    let mut newcomer = Device::new();
    let fetch = newcomer.pull(&store).await.expect("leitura");

    assert_eq!(fetch.snapshots.len(), 1);
    assert!(fetch.batches.is_empty(), "os lotes foram podados");
    assert_eq!(newcomer.hosts(), pairs(&[("a", "um"), ("b", "dois")]));
}

#[tokio::test]
async fn a_file_from_another_key_is_reported_as_unreadable() {
    let store = MemoryStore::new();
    let mut device = Device::new();
    device.save("a", "servidor");
    let batch = device.log.pending[0].clone();

    let folder = steps::prepare_push(&store, VAULT, &header(1))
        .await
        .expect("pasta");
    let foreign = encrypt_remote_blob(
        &batch,
        &OTHER_KEY,
        &remote_aad(VAULT, RemoteObjectKind::Batch),
    )
    .expect("cifra");
    let created = store
        .create(&folder, &batch.file_name(), foreign)
        .await
        .expect("arquivo");

    let mut reader = Device::new();
    let fetch = reader.pull(&store).await.expect("leitura");

    assert!(fetch.batches.is_empty());
    assert_eq!(fetch.unreadable, vec![created.id]);
}

#[tokio::test]
async fn a_renamed_snapshot_is_not_accepted() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    first.save("a", "um");
    first.round(&store).await;
    first.compact(&store).await.expect("compactacao");

    let original = store
        .names(VAULT)
        .into_iter()
        .find(|name| name.starts_with(REMOTE_SNAPSHOT_PREFIX))
        .expect("snapshot");
    let forged = format!("{}{}.bin", REMOTE_SNAPSHOT_PREFIX, uuid::Uuid::now_v7());
    store.rename(VAULT, &original, &forged);

    let mut reader = Device::new();
    let fetch = reader.pull(&store).await.expect("leitura");

    assert!(fetch.snapshots.is_empty());
    assert_eq!(fetch.unreadable.len(), 1);
}

#[tokio::test]
async fn a_batch_from_a_newer_schema_asks_for_an_update() {
    let store = MemoryStore::new();
    let mut device = Device::new();
    device.save("a", "servidor");
    let mut batch = device.log.pending[0].clone();
    batch.schema_version = MUTATION_SCHEMA_VERSION + 1;

    let folder = steps::prepare_push(&store, VAULT, &header(1))
        .await
        .expect("pasta");
    let bytes = encrypt_remote_blob(&batch, &KEY, &remote_aad(VAULT, RemoteObjectKind::Batch))
        .expect("cifra");
    store
        .create(&folder, &batch.file_name(), bytes)
        .await
        .expect("arquivo");

    let mut reader = Device::new();
    let error = reader.pull(&store).await.expect_err("versao futura");
    assert_eq!(error.to_string(), "sync_requires_update");
}

#[tokio::test]
async fn a_cancelled_round_stops_before_touching_the_store() {
    let store = MemoryStore::new();
    let mut first = Device::new();
    first.save("a", "servidor");
    first.round(&store).await;
    let before = store.names(VAULT);

    let mut second = Device::new();
    second.save("b", "outro");
    second.cancel.cancel();

    let read = second.pull(&store).await.expect_err("leitura cancelada");
    let sent = second.push(&store).await.expect_err("envio cancelado");
    let compacted = second.compact(&store).await.expect_err("compactacao");

    for error in [read, sent, compacted] {
        assert_eq!(error.to_string(), "sync_cancelled");
    }
    assert_eq!(store.names(VAULT), before, "nenhum arquivo novo");
    assert_eq!(second.log.pending.len(), 1, "o lote continua na fila");
}

#[tokio::test]
async fn deleting_the_backup_removes_the_vault_folder() {
    let store = MemoryStore::new();
    let mut device = Device::new();
    device.save("a", "servidor");
    device.round(&store).await;

    steps::delete_backup(&store, VAULT).await.expect("remocao");
    steps::delete_backup(&store, VAULT)
        .await
        .expect("remover de novo nao falha");

    assert!(store.list_vaults().await.expect("cofres").is_empty());
    let seen = BTreeSet::new();
    let fetch = steps::fetch_remote(&store, &device.reporter, &KEY, VAULT, &device.cancel, &seen)
        .await
        .expect("leitura");
    assert_eq!(fetch.remote_batch_count, 0);
}
