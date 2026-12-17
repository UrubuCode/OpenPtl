use std::collections::BTreeSet;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    diff_snapshot, HlcClock, LogicalSnapshot, MutationBatch, MutationState, RemoteSnapshot,
};
use crate::constants::MUTATION_SCHEMA_VERSION;

/// Diário local do dispositivo. Fica cifrado em `mutations.bin` e nunca sobe
/// para o Drive: o que trafega são os lotes, não este arquivo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationStore {
    pub version: u32,
    /// Identidade deste aparelho. Gerada uma vez e nunca reaproveitada em
    /// outro, porque é ela que desempata marcas iguais.
    pub device_id: Uuid,
    #[serde(default)]
    pub clock: HlcClock,
    #[serde(default)]
    pub state: MutationState,
    /// Lotes já aplicados localmente e ainda não enviados. É o que torna o
    /// aplicativo utilizável offline.
    #[serde(default)]
    pub pending: Vec<MutationBatch>,
    /// Arquivos do Drive já processados, por id. O id é estável, então o nome
    /// do arquivo pode ser opaco e ainda assim ninguém baixa duas vezes.
    #[serde(default)]
    pub applied_files: BTreeSet<String>,
    /// Ligado enquanto o cofre está sendo reescrito a partir do log.
    ///
    /// Uma queda no meio deixava o cofre com o dado remoto e o diário sem, e a
    /// captura seguinte reemitia esse dado como edição local com marca nova,
    /// vencendo edições concorrentes dos outros aparelhos. Com a marca, o
    /// próximo desbloqueio refaz a materialização antes de capturar qualquer
    /// coisa.
    #[serde(default)]
    pub needs_materialize: bool,
    /// Lotes já incorporados, por id. Protege contra o mesmo lote chegar em
    /// dois arquivos distintos, o que acontece quando um envio é repetido
    /// depois de a resposta se perder.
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
            applied_mutations: BTreeSet::new(),
            base_snapshot: None,
        }
    }

    /// Registra o que mudou desde a última chamada. Devolve `None` quando nada
    /// mudou — chamar isto a cada gravação do cofre é barato por isso.
    pub fn record_local(&mut self, snapshot: &LogicalSnapshot) -> Option<&MutationBatch> {
        let now = Utc::now().timestamp();
        let device = self.device_id;
        let ops = diff_snapshot(&self.state, snapshot, &mut self.clock, device, now);
        if ops.is_empty() {
            return None;
        }

        self.state.apply_all(&ops);
        let stamp = super::Stamp::new(self.clock.last(), device);
        let batch = MutationBatch::new(device, stamp, self.base_snapshot, ops);
        self.applied_mutations.insert(batch.mutation_id);
        self.pending.push(batch);
        self.pending.last()
    }

    /// Incorpora um lote vindo de outro aparelho. Devolve `false` quando ele
    /// já era conhecido.
    pub fn ingest(&mut self, batch: &MutationBatch) -> bool {
        if !self.applied_mutations.insert(batch.mutation_id) {
            return false;
        }
        // Adiantar o relógio antes de aplicar é o que dá causalidade: uma
        // edição local feita depois disto fica necessariamente à frente.
        self.clock.observe(batch.stamp.hlc, Utc::now().timestamp());
        self.state.apply_all(&batch.ops);
        true
    }

    /// Adota um snapshot remoto FUNDINDO, nunca substituindo.
    ///
    /// Ver `MutationState::merge`: substituir era o que permitia reverter o
    /// cofre inteiro republicando um snapshot antigo.
    pub fn adopt(&mut self, snapshot: &RemoteSnapshot) {
        self.state.merge(&snapshot.state);
        // A base só avança: adotar um snapshot mais antigo não pode fazer o
        // aparelho esquecer a base que ele já tinha.
        let newer = match self.base_snapshot {
            None => true,
            // UUIDv7 guarda o timestamp nos bits mais significativos, então
            // comparar numericamente ordena por tempo. Empate no mesmo
            // milissegundo cai nos bits aleatórios, o que é arbitrário mas
            // determinístico.
            Some(current) => snapshot.snapshot_id.as_u128() >= current.as_u128(),
        };
        if newer {
            self.base_snapshot = Some(snapshot.snapshot_id);
        }
        self.applied_mutations.extend(snapshot.covered.iter());
        if let Some(stamp) = self.state.max_stamp() {
            self.clock.observe(stamp.hlc, Utc::now().timestamp());
        }
        // Os lotes locais ainda não enviados continuam válidos: eles têm marca
        // própria e o LWW os reconcilia contra o snapshot.
        let pending = std::mem::take(&mut self.pending);
        for batch in &pending {
            self.state.apply_all(&batch.ops);
        }
        self.pending = pending;
    }

    /// Marca um lote como enviado, guardando o id do arquivo criado no Drive
    /// para que a próxima leitura não o baixe de volta.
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
    }

    pub fn snapshot_now(&self) -> RemoteSnapshot {
        RemoteSnapshot {
            schema_version: MUTATION_SCHEMA_VERSION,
            snapshot_id: Uuid::now_v7(),
            device_id: self.device_id,
            created_at: Utc::now().timestamp(),
            state: self.state.clone(),
            covered: self.applied_mutations.iter().copied().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert!(store.record_local(&snapshot).is_some());
        assert!(store.record_local(&snapshot).is_none());
        assert_eq!(store.pending.len(), 1);
    }

    #[test]
    fn the_same_batch_is_never_applied_twice() {
        let mut source = MutationStore::new();
        source.record_local(&snapshot_of(&[("a", "srv")]));
        let batch = source.pending[0].clone();

        let mut target = MutationStore::new();
        assert!(target.ingest(&batch));
        assert!(!target.ingest(&batch));
    }

    #[test]
    fn two_devices_converge_regardless_of_exchange_order() {
        let mut left = MutationStore::new();
        let mut right = MutationStore::new();

        left.record_local(&snapshot_of(&[("a", "esquerda")]));
        right.record_local(&snapshot_of(&[("b", "direita")]));

        let from_left = left.pending.clone();
        let from_right = right.pending.clone();

        for batch in &from_right {
            left.ingest(batch);
        }
        for batch in from_left.iter().rev() {
            right.ingest(batch);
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
        source.record_local(&snapshot_of(&[("a", "do-snapshot")]));
        let snapshot = source.snapshot_now();

        let mut target = MutationStore::new();
        target.record_local(&snapshot_of(&[("b", "local")]));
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
        store.record_local(&snapshot_of(&[("a", "valor-antigo")]));
        let old_snapshot = store.snapshot_now();

        // A credencial e rotacionada e um host novo aparece depois dele.
        store.record_local(&snapshot_of(&[
            ("a", "valor-rotacionado"),
            ("b", "host-novo"),
        ]));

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
        store.record_local(&snapshot_of(&[("a", "um")]));
        let older = store.snapshot_now();

        store.record_local(&snapshot_of(&[("a", "dois")]));
        let newer = store.snapshot_now();

        store.adopt(&newer);
        let base_after_newer = store.base_snapshot;
        store.adopt(&older);

        assert_eq!(
            store.base_snapshot, base_after_newer,
            "a base recuou ao adotar um snapshot mais antigo"
        );
    }
}
