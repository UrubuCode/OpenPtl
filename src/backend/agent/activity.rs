//! What the AI did, so the user can follow along. In memory only, and gone on
//! lock: command and output may contain a secret, which is also why they do not
//! go to the journal.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::libs::cancel::CancelToken;

const CAPACITY: usize = 200;
/// How much of the stored output goes to the screen. The AI receives more
/// than this.
const SHOWN_OUTPUT: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEvent {
    pub id: u64,
    pub time: String,
    pub agent: String,
    pub server: String,
    /// The command, or what was attempted.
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
    /// Signal of the vault the list belongs to.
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
            outcome: "waiting for you".into(),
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
        // Goes through the cleanup: locking is news to the screen too.
        drop(self.lock());
        self.revision.load(Ordering::Relaxed)
    }

    pub(super) fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Empties the list if the vault it belongs to has already locked.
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
