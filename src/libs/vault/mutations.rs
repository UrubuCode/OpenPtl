use crate::libs::known_hosts::{parse_trusted_hosts, render_trusted_hosts, TrustedHost};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::*;
use crate::libs::models::NotesBinPayload;
use crate::libs::mutations::{
    EntityKind, LogicalSnapshot, MutationBatch, MutationStore, RemoteHeader, RemoteSnapshot,
};

/// Domínios que atravessam dispositivos.
///
/// `window_state` e os metadados de sincronia ficam de fora de propósito: são
/// estado do aparelho, e sincronizá-los faria o celular arrastar a janela do
/// desktop.
const SYNCED_KINDS: [EntityKind; 6] = [
    EntityKind::Connection,
    EntityKind::Keychain,
    EntityKind::Note,
    EntityKind::AuthServer,
    EntityKind::Settings,
    EntityKind::KnownHosts,
];

impl VaultManager {
    /// Identificador do cofre: o nome do diretorio em que ele vive.
    pub fn vault_id(&self) -> String {
        self.storage_root
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub fn device_id(&self) -> Result<uuid::Uuid> {
        Ok(self.read_mutation_store()?.device_id)
    }

    /// O diário usa o mesmo envelope dos objetos remotos, com corpo JSON.
    ///
    /// O resto do cofre é bincode, mas o mapa CRDT guarda valores de campo
    /// como `serde_json::Value`, que um formato posicional não sabe ler de
    /// volta — precisa ser autodescritivo.
    pub(super) fn read_mutation_store(&self) -> Result<MutationStore> {
        if !self.mutations_path.exists() {
            return Ok(MutationStore::new());
        }
        let key = self.journal_key()?;
        let bytes = fs::read(&self.mutations_path)
            .with_context(|| format!("Falha ao ler arquivo {}", self.mutations_path.display()))?;
        decrypt_remote_blob(&bytes, &key, &self.aad_for(MUTATIONS_FILE_NAME, ""))
            .context("Falha ao decodificar mutations.bin")
    }

    pub(super) fn write_mutation_store(&self, store: &MutationStore) -> Result<()> {
        let key = self.journal_key()?;
        let bytes = encrypt_remote_blob(store, &key, &self.aad_for(MUTATIONS_FILE_NAME, ""))?;
        if let Some(parent) = self.mutations_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Falha ao criar diretorio {}", parent.display()))?;
        }
        write_atomic(&self.mutations_path, &bytes)
    }

    /// Retrato lógico do que o cofre guarda agora.
    fn logical_snapshot(&self) -> Result<LogicalSnapshot> {
        let payload = self.payload()?;
        let mut snapshot = LogicalSnapshot::new(SYNCED_KINDS.to_vec());

        for profile in &payload.connections {
            snapshot.insert(EntityKind::Connection, &profile.id, profile)?;
        }
        for entry in &payload.keychain {
            snapshot.insert(EntityKind::Keychain, &entry.id, entry)?;
        }
        // Servidores vindos da lista oficial não entram no log: eles são
        // buscados no GitHub a cada login, e replicá-los faria a lista brigar
        // com a origem.
        for server in payload.auth_servers.iter().filter(|item| !item.from_remote) {
            snapshot.insert(EntityKind::AuthServer, &server.id, server)?;
        }
        snapshot.insert(EntityKind::Settings, "", &payload.settings)?;

        for note in &self.read_notes_store()?.notes {
            snapshot.insert(EntityKind::Note, &note.id, note)?;
        }

        // Um registro por host, não o arquivo inteiro num campo. Revogar um
        // host deixa de depender de reescrever a linha dos outros.
        for host in parse_trusted_hosts(&self.read_known_hosts_store()?) {
            let id = host.record_id();
            snapshot.insert(EntityKind::KnownHost, &id, &host)?;
        }

        Ok(snapshot)
    }

    /// Compara o cofre com o log e enfileira um lote quando algo mudou.
    ///
    /// A fila é local: a alteração já vale neste aparelho antes de qualquer
    /// rede. Enviar primeiro e só então aplicar deixaria o aplicativo
    /// inutilizável offline, sem ganhar segurança nenhuma — o Drive não sabe
    /// rejeitar um envio conflitante.
    pub(super) fn capture_mutations(&mut self) -> Result<()> {
        if self.runtime.materializing || !self.runtime.unlocked {
            return Ok(());
        }

        let mut store = self.read_mutation_store()?;

        // Materialização pendente significa que o diário está à frente do
        // cofre. Capturar aqui compararia o cofre ANTIGO contra o estado NOVO
        // do diário e emitiria o retrocesso como edição local, desfazendo o
        // que acabou de chegar dos outros aparelhos. Refaz antes de capturar.
        //
        // A marca de runtime não cobre este caso: ela volta a `false` quando a
        // materialização falha com erro, e não só quando o processo cai.
        if store.needs_materialize {
            self.materialize_from_store(&store)?;
            store = self.read_mutation_store()?;
        }

        let snapshot = self.logical_snapshot()?;
        if store.record_local(&self.vault_id(), &snapshot).is_none() {
            return Ok(());
        }
        self.write_mutation_store(&store)
    }

    /// Refaz uma materialização que uma queda interrompeu.
    ///
    /// O diário é a fonte: ele foi gravado antes do cofre, justamente para
    /// que este caminho exista.
    pub(super) fn recover_interrupted_materialization(&mut self) -> Result<()> {
        let store = self.read_mutation_store()?;
        if !store.needs_materialize {
            return Ok(());
        }
        self.materialize_from_store(&store)
    }

    /// Reescreve o cofre a partir do log, de forma recuperável.
    ///
    /// A ordem importa: o diário vai ao disco PRIMEIRO, com a marca ligada,
    /// porque é ele que guarda o estado de onde o cofre será reescrito. Só
    /// depois de o cofre estar gravado a marca é desligada.
    pub(super) fn materialize_from_store(&mut self, store: &MutationStore) -> Result<()> {
        self.assert_unlocked()?;

        let mut marked = store.clone();
        marked.needs_materialize = true;
        self.write_mutation_store(&marked)?;

        self.runtime.materializing = true;
        let outcome = self.materialize_inner(store);
        self.runtime.materializing = false;
        outcome?;

        let mut done = store.clone();
        done.needs_materialize = false;
        self.write_mutation_store(&done)
    }

    fn materialize_inner(&mut self, store: &MutationStore) -> Result<()> {
        let state = &store.state;
        let mut connections = Vec::new();
        for (id, object) in state.live_records(EntityKind::Connection) {
            let mut profile: ConnectionProfile =
                record_into(ConnectionProfile::default(), &id, &object)?;
            profile.normalize_protocols();
            connections.push(profile);
        }

        let mut keychain = Vec::new();
        for (id, object) in state.live_records(EntityKind::Keychain) {
            keychain.push(record_into::<KeychainEntry>(
                KeychainEntry::default(),
                &id,
                &object,
            )?);
        }

        let mut local_servers = Vec::new();
        for (id, object) in state.live_records(EntityKind::AuthServer) {
            local_servers.push(record_into::<AuthServer>(
                AuthServer::default_server(),
                &id,
                &object,
            )?);
        }

        let mut notes = Vec::new();
        for (id, object) in state.live_records(EntityKind::Note) {
            notes.push(record_into::<Note>(Note::default(), &id, &object)?);
        }

        let settings = match state.singleton(EntityKind::Settings) {
            Some(object) => record_into::<AppSettings>(AppSettings::default(), "", &object)?,
            None => self.payload()?.settings.clone(),
        };

        // Reconstrói o arquivo a partir dos registros vivos, em ordem
        // determinística: a ordem de `live_records` é por id, que é hash.
        let mut hosts = Vec::new();
        for (id, object) in state.live_records(EntityKind::KnownHost) {
            hosts.push(record_into::<TrustedHost>(
                TrustedHost::default(),
                &id,
                &object,
            )?);
        }
        let known_hosts = render_trusted_hosts(&hosts);

        {
            let payload = self.payload_mut()?;
            payload.connections = connections;
            payload.keychain = keychain;
            payload.settings = settings;
            // Os servidores oficiais são preservados: eles não vivem no log.
            let mut servers: Vec<AuthServer> = payload
                .auth_servers
                .iter()
                .filter(|item| item.from_remote)
                .cloned()
                .collect();
            servers.extend(local_servers);
            payload.auth_servers = servers;
            ensure_default_server(&mut payload.auth_servers);
        }

        self.write_notes_store(&NotesBinPayload {
            version: CURRENT_PAYLOAD_VERSION,
            notes,
        })?;
        self.write_known_hosts_store(&known_hosts)?;
        self.write_known_hosts_file(&known_hosts)?;
        self.persist()
    }

    /// Lotes ainda não enviados, na ordem em que foram gerados.
    pub fn pending_batches(&self, session: &SyncSession) -> Result<Vec<MutationBatch>> {
        self.authorize(session)?;
        Ok(self.read_mutation_store()?.pending)
    }

    pub fn mutation_state_seen_file(&self, file_id: &str) -> Result<bool> {
        Ok(self.read_mutation_store()?.has_seen_file(file_id))
    }

    /// Registra arquivos remotos como já processados sem aplicá-los.
    ///
    /// Serve para os que não descriptografam: sem isso o aplicativo os
    /// baixaria de novo em toda sincronia, sem nunca conseguir usá-los.
    pub fn quarantine_files(&mut self, session: &SyncSession, file_ids: &[String]) -> Result<()> {
        self.authorize(session)?;
        if file_ids.is_empty() {
            return Ok(());
        }
        let mut store = self.read_mutation_store()?;
        for id in file_ids {
            store.quarantine_file(id);
        }
        self.write_mutation_store(&store)
    }

    /// Confirma o envio de um lote e guarda o id do arquivo criado no Drive.
    pub fn confirm_pushed(
        &mut self,
        session: &SyncSession,
        mutation_id: uuid::Uuid,
        file_id: &str,
    ) -> Result<()> {
        self.authorize(session)?;
        let mut store = self.read_mutation_store()?;
        store.mark_pushed(mutation_id, file_id);
        self.write_mutation_store(&store)
    }

    /// Incorpora lotes recebidos e reescreve o cofre quando algum era novo.
    pub fn ingest_remote(
        &mut self,
        session: &SyncSession,
        batches: &[(String, MutationBatch)],
        snapshots: Vec<(String, RemoteSnapshot)>,
    ) -> Result<bool> {
        self.authorize(session)?;
        let vault_id = self.vault_id();
        let mut store = self.read_mutation_store()?;
        let mut changed = false;

        // Todos os snapshots, fundidos. Ler so o mais recente fazia o snapshot
        // de um aparelho que compactou em paralelo nunca ser lido, e a
        // compactacao seguinte o apagava como obsoleto.
        for (file_id, snapshot) in snapshots {
            if store.has_seen_file(&file_id) {
                continue;
            }
            store.adopt(&snapshot);
            store.mark_file_seen(&file_id);
            store.clear_quarantine(&file_id);
            changed = true;
        }

        for (file_id, batch) in batches {
            if store.has_seen_file(file_id) {
                continue;
            }
            changed |= store.ingest(&vault_id, batch);
            store.mark_file_seen(file_id);
            // Abriu: sai da quarentena. Um arquivo que estava ilegível por
            // motivo passageiro não deve carregar tentativas para sempre.
            store.clear_quarantine(file_id);
        }

        if !changed {
            self.write_mutation_store(&store)?;
            return Ok(false);
        }

        self.materialize_from_store(&store)?;
        Ok(true)
    }

    /// Lacunas abertas: aparelhos cuja historia tem buraco.
    ///
    /// Nao bloqueia nada -- o CRDT e comutativo e o lote fora de ordem ja foi
    /// aplicado. E sinal de integridade: se persistir, o Drive deixou de
    /// entregar o que algum aparelho publicou.
    pub fn sync_gaps(&self, session: &SyncSession) -> Result<Vec<(uuid::Uuid, u64)>> {
        self.authorize(session)?;
        Ok(self
            .read_mutation_store()?
            .open_gaps()
            .into_iter()
            .collect())
    }

    /// Estado completo para publicar como snapshot de compactação.
    pub fn snapshot_for_compaction(&self, session: &SyncSession) -> Result<RemoteSnapshot> {
        self.authorize(session)?;
        Ok(self.read_mutation_store()?.snapshot_now())
    }

    pub fn adopt_compaction(
        &mut self,
        session: &SyncSession,
        snapshot: &RemoteSnapshot,
        file_id: &str,
    ) -> Result<()> {
        self.authorize(session)?;
        let mut store = self.read_mutation_store()?;
        store.base_snapshot = Some(snapshot.snapshot_id);
        store.mark_file_seen(file_id);
        self.write_mutation_store(&store)
    }

    /// Semeia o log com tudo o que já existe no cofre. Usado quando o
    /// aparelho tem dados mas nunca sincronizou.
    pub fn seed_mutations(&mut self) -> Result<()> {
        self.capture_mutations()
    }

    /// Abre uma sessão de sincronia, provando posse deste cofre destrancado.
    ///
    /// A rede nunca roda com o cadeado na mão: a fachada pega a sessão, solta
    /// o cadeado e só volta a ele para aplicar o resultado — mas agora toda
    /// volta passa por `authorize`.
    pub fn begin_sync(&self) -> Result<SyncSession> {
        let guard = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Cofre trancado"))?;

        Ok(SyncSession {
            id: guard.id,
            vault_id: self.vault_id(),
            key: self.remote_object_key()?,
            header: self.remote_header()?,
            cancel: guard.token(),
        })
    }

    /// Onde a sincronia parou: o que já foi visto e qual é a base.
    pub fn sync_cursor(&self, session: &SyncSession) -> Result<SyncCursor> {
        self.authorize(session)?;
        let store = self.read_mutation_store()?;
        Ok(SyncCursor {
            seen: store.applied_files.clone(),
            base_snapshot: store.base_snapshot,
        })
    }

    /// Cancela a rodada em voo sem trancar o cofre.
    ///
    /// Troca o guarda por um novo: o token antigo e cancelado, derrubando a
    /// rodada, e a proxima rodada comeca com um token limpo. A versao anterior
    /// usava uma bandeira global que `fetch_remote` nunca limpava, entao depois
    /// de um cancelamento toda rodada com algo a baixar morria.
    pub fn cancel_sync(&mut self) {
        if self.runtime.session.is_some() {
            self.runtime.session = Some(SessionGuard::new());
        }
    }

    /// Recusa uma sessão que não é mais deste cofre destrancado.
    ///
    /// É o ponto único que impede a mistura entre cofres: trocar de cofre ou
    /// trancar troca (ou apaga) a sessão do runtime, e qualquer escrita de uma
    /// rodada antiga passa a ser rejeitada antes de tocar o disco.
    pub(crate) fn authorize(&self, session: &SyncSession) -> Result<()> {
        if session.cancel.is_cancelled() {
            return Err(anyhow!("Rodada de sincronia cancelada"));
        }
        let current = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Cofre trancado durante a sincronia"))?;
        if current.id != session.id || self.vault_id() != session.vault_id {
            return Err(anyhow!("Cofre trocado durante a sincronia"));
        }
        Ok(())
    }

    /// Cabeçalho publicado no Drive.
    ///
    /// Carrega os parâmetros do KDF e a chave mestra embrulhada: sem eles um
    /// aparelho novo não chega à mesma chave. O embrulho é o mesmo que está no
    /// cabeçalho local, então o Drive não ganha nada que o disco já não desse.
    pub fn remote_header(&self) -> Result<RemoteHeader> {
        let local = self.read_openptl_file()?;
        Ok(RemoteHeader {
            schema_version: crate::constants::MUTATION_SCHEMA_VERSION,
            kdf: local.kdf,
            wrapped_key: local.wrapped_key,
            created_at: local.created_at,
        })
    }

    /// Confere a senha mestre contra o cabeçalho remoto, antes de baixar
    /// qualquer coisa. Desembrulhar a chave mestra É a verificação.
    pub fn password_matches_header(header: &RemoteHeader, password: &str) -> Result<bool> {
        let wrapping = derive_wrapping_key(password.trim(), &header.kdf)?;
        Ok(unwrap_master_key(&wrapping, &header.wrapped_key, &header.kdf).is_ok())
    }
}

/// Posse comprovada de um cofre destrancado, exigida por toda operação de
/// sincronia.
///
/// Antes a rodada levava só uma cópia dos dados (`SyncContext`) e reencontrava
/// o cofre pelo mutex várias vezes. Trocar de cofre no meio da rodada fazia os
/// lotes de A serem materializados em B, e a fila de B subir para a pasta de A
/// cifrada com a chave de A. O `id` aqui é conferido contra o do cofre a cada
/// chamada: sessão vencida aborta sem escrever nada.
///
/// Sem `Clone` nem `Debug` de propósito: a chave mestra está dentro.
pub struct SyncSession {
    id: uuid::Uuid,
    /// Cofre a que esta sessão pertence. É o nome do diretório local e o da
    /// pasta remota, o que mantém os dois lados alinhados sem outro registro.
    pub vault_id: String,
    pub key: Zeroizing<[u8; 32]>,
    pub header: RemoteHeader,
    /// Cancelado quando o cofre tranca ou é trocado.
    pub cancel: CancelToken,
}

/// A parte do estado de sincronia que a rodada lê para montar o pedido.
#[derive(Debug, Clone, Default)]
pub struct SyncCursor {
    pub seen: std::collections::BTreeSet<String>,
    pub base_snapshot: Option<uuid::Uuid>,
}

/// Monta o registro sobre um valor padrão para que campos ausentes — ou
/// anulados por uma mutação — não impeçam a desserialização.
fn record_into<T: DeserializeOwned + serde::Serialize>(
    base: T,
    id: &str,
    object: &Map<String, Value>,
) -> Result<T> {
    let mut merged = match serde_json::to_value(&base)? {
        Value::Object(map) => map,
        _ => Map::new(),
    };

    for (field, value) in object {
        if value.is_null() {
            continue;
        }
        merged.insert(field.clone(), value.clone());
    }
    if merged.contains_key("id") {
        merged.insert("id".to_string(), Value::String(id.to_string()));
    }

    serde_json::from_value(Value::Object(merged))
        .with_context(|| format!("Falha ao materializar registro {id}"))
}
