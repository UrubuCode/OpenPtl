//! O que a IA fez, para o usuário acompanhar. Só em memória, e some ao trancar:
//! comando e saída podem conter segredo, e por isso também não vão ao diário.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::libs::cancel::CancelToken;

const CAPACITY: usize = 200;
/// Da saída guardada para a tela. A IA recebe mais que isto.
const SHOWN_OUTPUT: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEvent {
    pub id: u64,
    pub time: String,
    pub agent: String,
    pub server: String,
    /// O comando, ou o que se tentou fazer.
    pub action: String,
    pub outcome: String,
    pub output: String,
}

#[derive(Default)]
pub(super) struct Activity {
    log: Mutex<Log>,
    revision: AtomicU64,
}

#[derive(Default)]
struct Log {
    events: VecDeque<AgentEvent>,
    last_id: u64,
    /// Sinal do cofre a que a lista pertence.
    vault: CancelToken,
}

impl Activity {
    pub(super) fn start(
        &self,
        vault: &CancelToken,
        agent: &str,
        server: &str,
        action: &str,
    ) -> u64 {
        let mut log = self.lock();
        log.vault = vault.clone();
        log.last_id += 1;
        let id = log.last_id;
        log.events.push_front(AgentEvent {
            id,
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            agent: agent.to_string(),
            server: server.to_string(),
            action: action.to_string(),
            outcome: "aguardando você".into(),
            output: String::new(),
        });
        log.events.truncate(CAPACITY);
        self.changed();
        id
    }

    pub(super) fn update(&self, id: u64, outcome: &str, output: &str) {
        let mut log = self.lock();
        if let Some(event) = log.events.iter_mut().find(|event| event.id == id) {
            event.outcome = outcome.to_string();
            event.output = shorten(output);
        }
        self.changed();
    }

    pub(super) fn events(&self) -> Vec<AgentEvent> {
        self.lock().events.iter().cloned().collect()
    }

    pub(super) fn revision(&self) -> u64 {
        // Passa pela limpeza: trancar também é novidade para a tela.
        drop(self.lock());
        self.revision.load(Ordering::Relaxed)
    }

    pub(super) fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Esvazia a lista se o cofre a que ela pertence já trancou.
    fn lock(&self) -> MutexGuard<'_, Log> {
        let mut log = self.log.lock().unwrap_or_else(|broken| broken.into_inner());
        if log.vault.is_cancelled() && !log.events.is_empty() {
            log.events.clear();
            self.changed();
        }
        log
    }
}

fn shorten(output: &str) -> String {
    if output.len() <= SHOWN_OUTPUT {
        return output.to_string();
    }
    let mut start = output.len() - SHOWN_OUTPUT;
    while !output.is_char_boundary(start) {
        start += 1;
    }
    format!("[...]\n{}", &output[start..])
}
