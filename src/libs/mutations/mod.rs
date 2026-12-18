//! Log de mutações: o formato que os dispositivos trocam entre si.
//!
//! Cada alteração local vira um lote imutável, identificado por UUID e datado
//! por relógio lógico. Aplicar o mesmo conjunto de lotes em qualquer ordem
//! produz o mesmo estado — é essa propriedade que permite sincronizar sem um
//! servidor que arbitre, já que o Drive não oferece compare-and-swap.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::constants::{
    MUTATION_BASE_SCHEMA_VERSION, MUTATION_LOGIN_SCHEMA_VERSION, MUTATION_PASSKEY_SCHEMA_VERSION,
    MUTATION_SCHEMA_VERSION,
};

mod diff;
mod hlc;
mod state;
mod store;

pub use diff::{diff_snapshot, LogicalSnapshot};
pub use hlc::{HlcClock, Stamp};
pub use state::{record_key, MutationState};
pub use store::MutationStore;

/// Domínios versionados pelo log. O nome de cada variante entra na chave dos
/// registros, então renomear uma delas invalida o histórico já publicado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Connection,
    Keychain,
    Note,
    AuthServer,
    Settings,
    KnownHosts,
    /// Um host confiável por registro. `KnownHosts` era um registro único com
    /// o arquivo inteiro num campo: LWW sobre o arquivo todo fazia um aceite
    /// vindo de conteúdo antigo desfazer uma revogação.
    ///
    /// No FIM do enum de propósito: bincode codifica variante por índice.
    KnownHost,
    /// Login de site. Quem não conhece a variante não lê o lote, por isso ele
    /// sai com a versão de esquema nova.
    SiteLogin,
    /// Chave de acesso. Também com versão de esquema própria.
    Passkey,
    /// Pasta de conexões.
    Group,
    /// Em que pasta está uma conexão.
    Placement,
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
        }
    }

    /// Primeira versão de esquema que conhece o domínio.
    pub fn schema_version(self) -> u32 {
        match self {
            EntityKind::Group | EntityKind::Placement => MUTATION_SCHEMA_VERSION,
            EntityKind::Passkey => MUTATION_PASSKEY_SCHEMA_VERSION,
            EntityKind::SiteLogin => MUTATION_LOGIN_SCHEMA_VERSION,
            _ => MUTATION_BASE_SCHEMA_VERSION,
        }
    }
}

/// Uma operação sobre um campo ou sobre um registro inteiro.
///
/// `Set` é granular por campo justamente para que dois dispositivos que editam
/// atributos diferentes do mesmo host não se sobrescrevam. `Delete` é lápide:
/// remover o registro de verdade faria uma mutação atrasada ressuscitá-lo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Cria (ou recria) o registro, declarando a lápide que o autor conhecia.
    ///
    /// É o que torna a ressurreição causal: um registro removido só volta se
    /// quem o recriou já tinha visto a remoção. Sem isso, um aparelho que nunca
    /// soube da remoção desfazia uma revogação só por editar um campo, e o
    /// registro voltava com os demais campos vazios.
    Create {
        entity: EntityKind,
        id: String,
        stamp: Stamp,
        /// Lápide reconhecida, se havia uma.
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

/// Cabeça da história de um aparelho: até onde ela foi contígua.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceHead {
    pub seq: u64,
    pub chain: [u8; 32],
}

/// Até onde cada aparelho foi visto, por `device_id`.
pub type VersionVector = BTreeMap<Uuid, u64>;

/// Um arquivo do log. É imutável: o nome dele no Drive é o `mutation_id` e
/// nunca é reescrito, o que dispensa qualquer trava no armazenamento remoto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationBatch {
    pub schema_version: u32,
    pub mutation_id: Uuid,
    pub device_id: Uuid,
    /// Posição deste lote na história do aparelho que o criou: 1, 2, 3…
    ///
    /// É o que torna uma lacuna detectável. O AEAD já impede forjar um lote,
    /// então basta a numeração para perceber que o lote 7 sumiu quando o 6 e o
    /// 8 estão na pasta.
    #[serde(default)]
    pub seq: u64,
    /// `chain` do lote anterior deste aparelho; zeros no primeiro.
    #[serde(default)]
    pub prev: [u8; 32],
    /// Resumo encadeado deste lote. Detecta bifurcação: o mesmo `device_id`
    /// produzindo duas histórias, o que acontece se alguém copiar o diretório
    /// do cofre para outra máquina.
    #[serde(default)]
    pub chain: [u8; 32],
    /// O que o autor já tinha aplicado dos outros aparelhos quando criou este
    /// lote. É por aqui que se detecta retenção da CAUDA: nenhum lote posterior
    /// do próprio aparelho denuncia o sumiço do último.
    #[serde(default)]
    pub seen: VersionVector,
    /// Marca do lote como um todo. As operações têm marcas próprias; esta
    /// serve para ordenar lotes na exibição e para avançar o relógio de quem
    /// recebe.
    pub stamp: Stamp,
    /// Snapshot sobre o qual o lote foi gerado, quando havia um.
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
        // Gerado uma única vez por lote e reaproveitado em toda retentativa: o
        // Drive não deduplica por nome, então reenviar com um id novo criaria
        // um segundo arquivo com o mesmo conteúdo.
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

    /// Nome do arquivo remoto. Opaco de propósito: prefixar com o dispositivo
    /// entregaria ao Drive quantos aparelhos existem e qual muda mais.
    /// Nome do arquivo remoto: opaco e sem relógio.
    ///
    /// O `mutation_id` é UUIDv7 e carrega o milissegundo em que a edição
    /// aconteceu LOCALMENTE, inclusive offline — mais do que o `createdTime` do
    /// próprio Drive revelaria. Como nada no código deriva o id a partir do
    /// nome, o nome passa a ser um resumo do id: estável entre retentativas,
    /// para não duplicar arquivo, e sem nada legível dentro.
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

    /// Recalcula o encadeamento para conferir o que chegou.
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

/// Resumo encadeado de um lote.
///
/// Inclui o `vault_id` para que um lote não possa ser apresentado como de
/// outro cofre, e o `prev` para que a história de um aparelho seja uma
/// corrente verificável.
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

/// Estado completo publicado periodicamente para que o log possa ser podado e
/// para que um dispositivo novo não precise reproduzir o histórico inteiro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSnapshot {
    pub schema_version: u32,
    pub snapshot_id: Uuid,
    pub device_id: Uuid,
    pub created_at: i64,
    pub state: MutationState,
    /// Lotes já incorporados: quem tem o snapshot pode ignorá-los.
    pub covered: Vec<Uuid>,
    /// Até onde a história de cada aparelho está resumida aqui.
    ///
    /// Resume o que `covered` lista item a item, e é o que permite dizer se
    /// uma lacuna já está coberta sem carregar todos os ids para sempre.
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

/// Cabeçalho do cofre remoto.
///
/// Carrega os parâmetros do KDF e a chave mestra embrulhada, porque sem eles um
/// aparelho novo não chega à mesma chave e não abriria nenhum lote. Não há
/// verificador separado: desembrulhar É a verificação, e assim o cabeçalho não
/// expõe nada derivado da chave a quem tem a pasta do Drive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteHeader {
    pub schema_version: u32,
    pub kdf: crate::libs::vault::KdfParams,
    pub wrapped_key: crate::libs::vault::WrappedKey,
    pub created_at: i64,
}

/// Só a versão do esquema, para ler um objeto remoto antes de decodificá-lo
/// por inteiro.
///
/// Separa "não é meu ou está corrompido" de "é de uma versão que eu ainda não
/// entendo": a segunda não pode marcar o arquivo como perdido, senão atualizar
/// o aplicativo não faz o aparelho reler o que ele deixou para trás.
#[derive(Debug, Clone, Deserialize)]
pub struct SchemaProbe {
    pub schema_version: u32,
}
