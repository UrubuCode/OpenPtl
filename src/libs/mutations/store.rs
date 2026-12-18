use std::collections::{BTreeMap, BTreeSet};

/// Quantas rodadas um arquivo ilegível é tentado antes de ser dado como
/// perdido. Três cobre o upload flagrado no meio sem insistir para sempre.
const QUARANTINE_MAX_TRIES: u32 = 3;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    diff_snapshot, DeviceHead, EntityKind, HlcClock, LogicalSnapshot, MutationBatch, MutationState,
    RemoteSnapshot, VersionVector,
};
use crate::constants::{MUTATION_LOGIN_SCHEMA_VERSION, MUTATION_SCHEMA_VERSION};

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
    /// Arquivos que não decifraram, com quantas tentativas já tiveram.
    ///
    /// Antes eles iam para `applied_files` e nunca mais eram baixados. Mas um
    /// arquivo pode estar ilegível por motivo passageiro — um upload em dois
    /// passos flagrado no meio, por exemplo — e marcá-lo como visto criava
    /// divergência permanente entre dois aparelhos honestos. Depois do limite
    /// de tentativas ele é dado como perdido de vez.
    #[serde(default)]
    pub quarantined: BTreeMap<String, u32>,
    /// Cabeça da própria história: `own_head.seq + 1` é o próximo lote.
    #[serde(default)]
    pub own_head: DeviceHead,
    /// Até onde a história de cada OUTRO aparelho chegou de forma contígua.
    #[serde(default)]
    pub heads: BTreeMap<Uuid, DeviceHead>,
    /// Lotes aplicados além de uma lacuna, por aparelho. O CRDT é comutativo,
    /// então eles valem; ficam aqui só para fechar a lacuna quando o que
    /// faltava chegar.
    #[serde(default)]
    pub beyond: BTreeMap<Uuid, BTreeSet<u64>>,
    /// Arquivos que EU subi e que nenhum snapshot cobriu ainda, por `seq`.
    ///
    /// É a checagem mais forte de retenção: se um deles sumiu da listagem, não
    /// é suspeita, é certeza — eu mesmo o publiquei.
    #[serde(default)]
    pub own_files: BTreeMap<u64, String>,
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
            quarantined: BTreeMap::new(),
            own_head: DeviceHead::default(),
            heads: BTreeMap::new(),
            beyond: BTreeMap::new(),
            own_files: BTreeMap::new(),
            applied_mutations: BTreeSet::new(),
            base_snapshot: None,
        }
    }

    /// Registra o que mudou desde a última chamada. Devolve `None` quando nada
    /// mudou — chamar isto a cada gravação do cofre é barato por isso.
    ///
    /// O `vault_id` entra no encadeamento: um lote não pode ser apresentado
    /// como pertencente a outro cofre.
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
    /// Incorpora um lote vindo de outro aparelho. Devolve `false` quando ele
    /// já era conhecido.
    pub fn ingest(&mut self, vault_id: &str, batch: &MutationBatch) -> bool {
        if !self.applied_mutations.insert(batch.mutation_id) {
            return false;
        }
        // Lotes do formato v1 trazem encadeamento. Um `chain` que nao confere
        // significa historia bifurcada -- o mesmo `device_id` produzindo duas
        // sequencias, o que acontece se alguem copiar o diretorio do cofre.
        // Aplicar assim mesmo manteria a convergencia, mas registrar a recusa
        // e mais honesto que fingir que esta tudo bem.
        if batch.seq > 0 && batch.chain != batch.expected_chain(vault_id) {
            return false;
        }
        // Adiantar o relógio antes de aplicar é o que dá causalidade: uma
        // edição local feita depois disto fica necessariamente à frente.
        self.clock.observe(batch.stamp.hlc, Utc::now().timestamp());
        self.state.apply_all(&batch.ops);
        self.record_arrival(batch);
        true
    }

    /// Avanca a cabeca do aparelho autor, guardando fora de ordem o que chegou
    /// adiantado.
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
            // Absorve o que ja tinha chegado adiantado e agora ficou contiguo.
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
            || self
                .quarantined
                .get(file_id)
                .map(|tries| *tries >= QUARANTINE_MAX_TRIES)
                .unwrap_or(false)
    }

    /// Registra que um arquivo nao decifrou. Volta a ser tentado ate o limite.
    pub fn quarantine_file(&mut self, file_id: &str) {
        let tries = self.quarantined.entry(file_id.to_string()).or_insert(0);
        *tries = tries.saturating_add(1);
    }

    /// Tira da quarentena: o arquivo finalmente abriu.
    pub fn clear_quarantine(&mut self, file_id: &str) {
        self.quarantined.remove(file_id);
    }

    pub fn snapshot_now(&self) -> RemoteSnapshot {
        // A menor versão que conhece o que há aqui: sem os domínios novos, o
        // aplicativo anterior ainda o lê.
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

    /// Ate onde a historia de cada aparelho esta resumida neste estado.
    ///
    /// Resume `covered`, que cresce sem limite: um numero por aparelho basta
    /// para dizer se uma lacuna ja esta coberta.
    pub fn frontier(&self) -> BTreeMap<Uuid, DeviceHead> {
        let mut frontier = self.heads.clone();
        frontier.insert(self.device_id, self.own_head);
        frontier
    }

    /// Lacunas abertas: aparelhos cuja historia tem buraco ou cauda retida.
    ///
    /// O CRDT e comutativo, entao um lote fora de ordem aplica na hora e vai
    /// para `beyond`. A lacuna nao bloqueia nada: e sinal de integridade, para
    /// avisar que o Drive deixou de entregar.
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
