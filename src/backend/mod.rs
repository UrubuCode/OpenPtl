//! Fachada única usada pela UI para alcançar o domínio.
//!
//! A camada de apresentação nunca toca `VaultManager`, arquivos ou tokio
//! diretamente: ela troca ações do usuário por chamadas deste módulo e
//! recebe de volta apenas modelos de domínio.
#![allow(dead_code)]

mod agent;
mod api;
mod apps;
mod autosync;
mod browser;
mod browser_import;
pub use browser_import::{ImportOutcome, ImportPlan};
mod connecting;
mod external_edit;
mod groups;
mod idle;
mod ledger;
mod local_channel;
mod session_state;
mod session_view;
pub mod sessions;
mod sftp;
mod sftp_ops;
mod sftp_text;
mod site_logins;
mod sync;
mod termius;
mod update;
mod vault_looks;
mod vaults;

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};
use tokio::runtime::Runtime;
use tokio::sync::Mutex as AsyncMutex;
use zeroize::Zeroizing;

use crate::constants::DEFAULT_VAULT_LABEL;
use crate::libs::cancel::CancelToken;
use crate::libs::instance_lock::InstanceLock;
use crate::libs::journal::Journal;
use crate::libs::known_hosts::known_hosts_list;
use crate::libs::models::{
    AppSettings, AuthServer, ConnectionProfile, KeychainEntry, KnownHostEntry, Note,
};
use crate::libs::ssh::certificate;
use crate::libs::ssh::keygen::{self, GeneratedKey, KeyAlgorithm};
use crate::libs::sync::{Reporter as SyncReporter, SyncManager};
use crate::libs::vault::{VaultManager, VaultRegistry};

pub use agent::{
    visible_command, AgentAnswer, AgentEvent, AgentQuestion, AgentScreen, QuestionKind,
};
pub use connecting::ConnectView;

pub use termius::TermiusSummary;

pub struct Backend {
    registry: Arc<Mutex<VaultRegistry>>,
    vault: Arc<Mutex<VaultManager>>,
    runtime: Runtime,
    sync: Arc<AsyncMutex<SyncManager>>,
    sync_reporter: SyncReporter,
    /// Cancela o login OAuth em voo. Fica fora do mutex do `SyncManager`
    /// porque o login o segura até o navegador responder.
    login_cancel: Arc<Mutex<CancelToken>>,
    journal: Journal,
    /// Soltar a trava ao encerrar fica a cargo do `Drop`.
    #[allow(dead_code)]
    instance_lock: InstanceLock,
    /// Avisado quando chega saida de terminal. Quem o define e a camada de
    /// interface, que sabe voltar pelo laco de eventos do Slint -- o backend
    /// nao conhece Slint, e nenhuma regra do CLAUDE.md permite que conheca.
    redraw: sessions::Redraw,
    /// Sessoes SSH abertas, por id.
    sessions: sessions::SharedSessions,
    idle: Arc<idle::IdleClock>,
    browser: Arc<browser::BrowserLink>,
    agent: Arc<agent::AgentLink>,
    auto_sync: autosync::AutoSync,
}

impl Backend {
    /// Diario de eventos, compartilhado com a interface.
    pub fn journal(&self) -> Journal {
        self.journal.clone()
    }

    pub fn new() -> Result<Self> {
        let mut registry = VaultRegistry::new()?;

        // Uma instância por máquina. Dois processos liam e regravavam o mesmo
        // diário de mutações: cada um aplicava a sua mutação sobre o estado que
        // leu, e o segundo a gravar apagava o lote do primeiro, que nunca subia
        // para o Drive. A gravação atômica impede arquivo pela metade, não
        // perda de atualização.
        let instance_lock = InstanceLock::acquire(registry.storage_root())?;
        // Sempre existe um cofre selecionado. Um índice vazio só acontece na
        // primeira execução; criar o cofre padrão aqui deixa a tela de abertura
        // com o mesmo fluxo de sempre, pedindo a senha mestre.
        if registry.list().is_empty() {
            registry.create(DEFAULT_VAULT_LABEL)?;
        }
        let vault = VaultManager::open_at(registry.selected_path()?)?;
        let storage_root = registry.storage_root().to_path_buf();
        let vault = Arc::new(Mutex::new(vault));
        let journal = Journal::new();
        let idle = Arc::new(idle::IdleClock::new());
        let browser = Arc::new(browser::BrowserLink::new(
            Arc::clone(&vault),
            Arc::clone(&idle),
            journal.clone(),
            &storage_root,
        ));

        let agent = Arc::new(agent::AgentLink::new(Arc::clone(&vault), journal.clone()));

        let backend = Self {
            registry: Arc::new(Mutex::new(registry)),
            vault,
            runtime: Runtime::new()?,
            sync: Arc::new(AsyncMutex::new(SyncManager::new())),
            sync_reporter: SyncReporter::new(),
            login_cancel: Arc::new(Mutex::new(CancelToken::new())),
            journal,
            instance_lock,
            redraw: Default::default(),
            sessions: Default::default(),
            idle,
            browser,
            agent,
            auto_sync: autosync::AutoSync::default(),
        };
        // Só em desenvolvimento até o instalador levar a ponte: versão publicada
        // não abre um canal que ninguém usa.
        if cfg!(debug_assertions) {
            backend.serve_browser(&storage_root);
        }
        // Sempre: a chave que liga o uso por IA está no cofre, e trancado não se
        // lê. Desligado, o canal só responde isso.
        backend.serve_agent(&storage_root);
        Ok(backend)
    }

    pub fn connections(&self) -> Result<Vec<ConnectionProfile>> {
        self.vault()?.connections_list()
    }

    pub fn connection(&self, id: &str) -> Result<ConnectionProfile> {
        self.vault()?.profile_by_id(id)
    }

    pub fn connection_save(&self, profile: ConnectionProfile) -> Result<ConnectionProfile> {
        self.vault()?.connection_save(profile)
    }

    pub fn connection_delete(&self, id: &str) -> Result<()> {
        self.vault()?.connection_delete(id)
    }

    pub fn settings(&self) -> Result<AppSettings> {
        self.vault()?.settings_get()
    }

    pub fn settings_update(&self, settings: AppSettings) -> Result<AppSettings> {
        self.vault()?.settings_update(settings)
    }

    pub fn keychain(&self) -> Result<Vec<KeychainEntry>> {
        self.vault()?.keychain_list()
    }

    pub fn keychain_entry(&self, id: &str) -> Result<KeychainEntry> {
        self.vault()?.keychain_by_id(id)
    }

    pub fn keychain_save(&self, entry: KeychainEntry) -> Result<KeychainEntry> {
        if let Some(public) = entry.public_key.as_deref() {
            let private = entry.private_key.as_ref().map(|key| key.expose());
            certificate::check(public, private, entry.passphrase.as_deref())?;
        }
        self.vault()?.keychain_save(entry)
    }

    pub fn keychain_delete(&self, id: &str) -> Result<()> {
        self.vault()?.keychain_delete(id)
    }

    /// Gera um par de chaves FORA da thread da interface.
    ///
    /// Gerar RSA 4096 custa segundos de CPU. Feito dentro do callback do
    /// Slint, isso congela a janela inteira — sem repintar, sem responder ao
    /// mouse —, e o sistema operacional acaba marcando o programa como "não
    /// está respondendo". O usuário conclui que travou, e tecnicamente ele
    /// está certo.
    ///
    /// Não toca no cofre: a chave volta para o formulário e só é gravada se
    /// a pessoa clicar em Salvar.
    pub fn keychain_generate_key<F>(
        &self,
        algorithm: KeyAlgorithm,
        comment: String,
        passphrase: String,
        on_done: F,
    ) where
        F: FnOnce(Result<GeneratedKey>) + Send + 'static,
    {
        let passphrase = Zeroizing::new(passphrase);
        self.runtime.spawn_blocking(move || {
            on_done(keygen::generate(
                algorithm,
                &comment,
                Some(passphrase.as_str()),
            ))
        });
    }

    pub fn notes(&self) -> Result<Vec<Note>> {
        self.vault()?.notes_list()
    }

    pub fn note(&self, id: &str) -> Result<Note> {
        self.notes()?
            .into_iter()
            .find(|note| note.id == id)
            .ok_or_else(|| anyhow!("Nota nao encontrada"))
    }

    pub fn note_save(&self, note: Note) -> Result<Note> {
        self.vault()?.note_save(note)
    }

    pub fn note_delete(&self, id: &str) -> Result<()> {
        self.vault()?.note_delete(id)
    }

    pub fn storage_path(&self) -> Result<String> {
        Ok(self.vault()?.storage_path().to_string_lossy().to_string())
    }

    pub fn known_hosts(&self) -> Result<Vec<KnownHostEntry>> {
        let path = self.vault()?.known_hosts_path();
        known_hosts_list(Some(&path.to_string_lossy()))
    }

    /// Remove um host e devolve o arquivo ao armazenamento protegido, para que
    /// a revogacao sobreviva ao proximo desbloqueio.
    /// Revoga um host confiavel.
    ///
    /// Nao edita mais o arquivo de trabalho para depois recapturar: a captura
    /// virou so aditiva, entao remover de la nao removeria do cofre. A remocao
    /// e operacao do cofre, que regenera o arquivo.
    pub fn known_host_remove(&self, line_raw: &str) -> Result<()> {
        self.vault()?.revoke_known_host(line_raw)
    }

    /// Servidores de autenticação disponíveis.
    pub fn auth_servers(&self) -> Result<Vec<AuthServer>> {
        self.vault()?.auth_servers_list()
    }

    pub fn selected_auth_server(&self) -> Result<AuthServer> {
        self.vault()?.selected_auth_server()
    }

    /// Escolhe por qual servidor a autenticação passa.
    pub fn select_auth_server(&self, id: &str) -> Result<()> {
        let mut settings = self.settings()?;
        settings.selected_auth_server_id = Some(id.to_owned());
        self.settings_update(settings)?;
        Ok(())
    }

    /// Recaptura o known_hosts de trabalho para o armazenamento protegido.
    /// Precisa rodar depois de qualquer aceite de host novo.
    pub fn capture_known_hosts(&self) -> Result<()> {
        self.vault()?.capture_known_hosts()
    }

    fn vault(&self) -> Result<MutexGuard<'_, VaultManager>> {
        self.vault
            .lock()
            .map_err(|_| anyhow!("Estado do cofre ficou inconsistente"))
    }
}
