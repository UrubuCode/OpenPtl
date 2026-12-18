//! Uso do OpenPtl por uma IA, pelo canal que `openptl mcp` repassa.
//!
//! Qualquer programa do mesmo usuário consegue abrir o canal, e nada do lado de
//! lá provaria quem é. A barreira é o usuário: tudo começa desligado, só
//! aparece o servidor liberado e toda conexão é confirmada na janela.

mod activity;
mod connections;
#[cfg(test)]
mod e2e;
mod questions;
mod requests;
mod server;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::browser_link::agent_channel_path;
use crate::libs::cancel::CancelToken;
use crate::libs::journal::Journal;
use crate::libs::models::AgentAccess;
use crate::libs::vault::VaultManager;

pub use activity::AgentEvent;
pub use questions::{AgentAnswer, AgentQuestion, QuestionKind};

pub(super) struct AgentLink {
    vault: Arc<Mutex<VaultManager>>,
    journal: Journal,
    connections: connections::Connections,
    questions: questions::Questions,
    activity: activity::Activity,
    /// Dispara em "Cortar acesso" e é trocado em seguida. Alcança também o que
    /// ainda está conectando, e por isso não está em `connections`.
    cut: Mutex<CancelToken>,
}

impl AgentLink {
    pub(super) fn new(vault: Arc<Mutex<VaultManager>>, journal: Journal) -> Self {
        Self {
            vault,
            journal,
            connections: Default::default(),
            questions: Default::default(),
            activity: Default::default(),
            cut: Default::default(),
        }
    }

    fn vault(&self) -> Result<MutexGuard<'_, VaultManager>> {
        self.vault
            .lock()
            .map_err(|_| anyhow!("Estado do cofre ficou inconsistente"))
    }

    fn save_access(&self, access: &AgentAccess) -> Result<()> {
        self.vault()?.agent_access_save(access)?;
        // Vale agora, e não só no próximo pedido.
        self.connections
            .cut_where(|connection| access.mode_of(&connection.profile.id).is_none());
        if !access.enabled {
            self.cut();
        }
        Ok(())
    }

    fn cut(&self) {
        let mut cut = self.cut.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *cut).cancel();
        drop(cut);
        if self.connections.cut_where(|_| true) > 0 {
            self.journal.info("Acesso da IA cortado pelo usuário");
        }
    }

    fn cut_signal(&self) -> CancelToken {
        let cut = self.cut.lock().unwrap_or_else(|e| e.into_inner());
        cut.clone()
    }
}

impl Backend {
    /// Começa a escutar. Sem canal o aplicativo segue funcionando.
    pub(super) fn serve_agent(&self, storage_root: &Path) {
        let link = Arc::clone(&self.agent);
        let path = agent_channel_path(storage_root);
        self.runtime.spawn(async move {
            let journal = link.journal.clone();
            if let Err(error) = server::serve(path, link).await {
                journal.warning(format!("Uso por IA indisponível: {error}"));
            }
        });
    }

    pub fn agent_access(&self) -> Result<AgentAccess> {
        self.vault()?.agent_access()
    }

    pub fn agent_access_save(&self, access: &AgentAccess) -> Result<()> {
        self.agent.save_access(access)
    }

    /// O que a IA pediu e espera resposta na janela.
    pub fn agent_question(&self) -> Option<AgentQuestion> {
        self.agent.questions.current()
    }

    pub fn agent_answer(&self, id: u64, answer: AgentAnswer) {
        self.agent.questions.answer(id, answer);
    }

    /// Muda a cada novidade; a janela só relê a lista quando ele anda.
    pub fn agent_revision(&self) -> u64 {
        self.agent.activity.revision()
    }

    /// Da mais recente para a mais antiga. Vazia com o cofre trancado.
    pub fn agent_activity(&self) -> Vec<AgentEvent> {
        self.agent.activity.events()
    }

    /// Servidores em que a IA está conectada agora.
    pub fn agent_connected(&self) -> Vec<String> {
        self.agent.connections.names()
    }

    pub fn agent_cut(&self) {
        self.agent.cut();
    }
}
