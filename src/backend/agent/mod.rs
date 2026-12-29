//! Use of OpenPtl by an AI, through the channel that `openptl mcp` relays.
//!
//! Any program of the same user can open the channel, and nothing on the other
//! side would prove who it is. The barrier is the user: everything starts off,
//! only the released server shows up and every connection is confirmed in the
//! window.

mod access;
mod activity;
mod connections;
#[cfg(test)]
mod e2e;
mod files;
mod manage;
mod manage_input;
mod questions;
mod requests;
mod screens;
mod server;
#[cfg(test)]
mod tests;
mod transfer;
mod uploads;
mod visible;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{anyhow, Result};

use super::api::ApiHost;
use super::Backend;
use crate::libs::browser_link::agent_channel_path;
use crate::libs::cancel::CancelToken;
use crate::libs::journal::Journal;
use crate::libs::models::AgentAccess;
use crate::libs::vault::VaultManager;

pub use activity::AgentEvent;
pub use questions::{AgentAnswer, AgentQuestion, QuestionKind};
pub use screens::AgentScreen;
pub use visible::visible_command;

pub(super) struct AgentLink {
    vault: Arc<Mutex<VaultManager>>,
    journal: Journal,
    connections: connections::Connections,
    screens: Arc<screens::Screens>,
    questions: questions::Questions,
    activity: activity::Activity,
    /// Fires on "Cut access" and is replaced right after. It also reaches
    /// what is still connecting, which is why it is not in `connections`.
    cut: Mutex<CancelToken>,
    /// Advances with every change the AI made to the vault.
    changes: AtomicU64,
    /// The way back to the route layer. See `backend::api`.
    api: ApiHost,
}

impl AgentLink {
    /// The way back to the route layer, for a bridge to serve route calls.
    pub(super) fn api(&self) -> &ApiHost {
        &self.api
    }

    pub(super) fn new(vault: Arc<Mutex<VaultManager>>, journal: Journal) -> Self {
        Self {
            vault,
            journal,
            connections: Default::default(),
            screens: Default::default(),
            questions: Default::default(),
            activity: Default::default(),
            cut: Default::default(),
            changes: Default::default(),
            api: Default::default(),
        }
    }

    fn vault(&self) -> Result<MutexGuard<'_, VaultManager>> {
        self.vault
            .lock()
            .map_err(|_| anyhow!("Vault state became inconsistent"))
    }

    fn save_access(&self, access: &AgentAccess) -> Result<()> {
        self.vault()?.agent_access_save(access)?;
        // Takes effect now, not only on the next request.
        self.connections
            .cut_where(|connection| access.mode_of(&connection.profile.id).is_none());
        if !access.enabled {
            self.cut();
        }
        Ok(())
    }

    /// Cut whatever the grants no longer cover.
    ///
    /// Called after the window writes `apps.bin`. Every request also
    /// re-checks the release, so nothing a cut session could still do
    /// would get through -- but "cannot do anything" is not the promise.
    /// The promise is that losing access closes the connection, because
    /// an application left connected is an application the person
    /// believes they revoked.
    pub(super) fn apps_changed(&self) -> Result<()> {
        let apps = self.vault()?.apps()?;
        self.connections.cut_where(|connection| {
            let Some(app) = apps.find(&connection.key) else {
                return true;
            };
            !app.active() || app.server(&connection.profile.id).is_none()
        });
        Ok(())
    }

    fn save_manage(&self, allowed: bool) -> Result<()> {
        self.vault()?.agent_manage_save(allowed)
    }

    fn cut(&self) {
        let mut cut = self.cut.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *cut).cancel();
        drop(cut);
        if self.connections.cut_where(|_| true) > 0 {
            self.journal.info("AI access cut by the user");
        }
    }

    /// The user closed the screen: the connection does not go on out of their
    /// sight.
    fn close_screen(&self, id: &str) {
        self.connections.cut(id);
        self.screens.remove(id);
    }

    /// Spends an enrolment code for a key that has just proved itself.
    ///
    /// Quiet on failure, and that is deliberate: a code already used, or
    /// expired, or simply wrong, must all look the same to whoever is
    /// trying them. The bridge learns nothing from the greeting either
    /// way -- what it finds out is that its routes answer
    /// `unauthorized_app`, which is the same thing it would see if the
    /// person had never made a code at all.
    pub(super) fn enrol(&self, code: &str, key: &str) {
        let Ok(mut vault) = self.vault() else {
            return;
        };
        if let Ok(app) = vault.enrolment_spend(code, key) {
            self.journal
                .info(format!("Application enrolled: {}", app.label));
        }
    }

    fn cut_signal(&self) -> CancelToken {
        let cut = self.cut.lock().unwrap_or_else(|e| e.into_inner());
        cut.clone()
    }
}

impl Backend {
    /// Starts listening. Without a channel the application keeps working.
    pub(super) fn serve_agent(&self, storage_root: &Path) {
        let link = Arc::clone(&self.agent);
        let path = agent_channel_path(storage_root);
        self.runtime.spawn(async move {
            let journal = link.journal.clone();
            if let Err(error) = server::serve(path, link).await {
                journal.warning(format!("AI access unavailable: {error}"));
            }
        });
    }

    pub fn agent_access(&self) -> Result<AgentAccess> {
        self.vault()?.agent_access()
    }

    pub fn agent_access_save(&self, access: &AgentAccess) -> Result<()> {
        self.agent.save_access(access)
    }

    /// Tell the agent the grants changed, so it can cut what is no
    /// longer covered. Called by the Applications screen after a save.
    pub fn agent_apps_changed(&self) -> Result<()> {
        self.agent.apps_changed()
    }

    /// May the AI organize the connections?
    pub fn agent_manage(&self) -> Result<bool> {
        self.vault()?.agent_manage()
    }

    pub fn agent_manage_save(&self, allowed: bool) -> Result<()> {
        self.agent.save_manage(allowed)
    }

    /// Changes when the AI alters the vault, and the window must reread the
    /// lists.
    pub fn agent_changes(&self) -> u64 {
        self.agent.changes.load(Ordering::Relaxed)
    }

    /// What the AI asked for and is waiting on an answer for in the window.
    pub fn agent_question(&self) -> Option<AgentQuestion> {
        self.agent.questions.current()
    }

    pub fn agent_answer(&self, id: u64, answer: AgentAnswer) {
        self.agent.questions.answer(id, answer);
    }

    /// Changes with every new event; the window only rereads the list when it
    /// moves.
    pub fn agent_revision(&self) -> u64 {
        self.agent.activity.revision()
    }

    /// From newest to oldest. Empty while the vault is locked.
    pub fn agent_activity(&self) -> Vec<AgentEvent> {
        self.agent.activity.events()
    }

    /// Servers the AI is connected to right now.
    pub fn agent_connected(&self) -> Vec<String> {
        self.agent.connections.names()
    }

    /// Terminals of the AI's connections, open or already closed.
    pub fn agent_screens(&self) -> Vec<AgentScreen> {
        self.agent.screens.all()
    }

    pub fn agent_screens_revision(&self) -> u64 {
        self.agent.screens.revision()
    }

    pub fn agent_screen_close(&self, id: &str) {
        self.agent.close_screen(id);
    }

    pub(super) fn agent_screen(&self, id: &str) -> Option<crate::libs::terminal_render::Screen> {
        self.agent.screens.screen(id)
    }

    /// A local gesture on an AI connection's screen. See `Screens::pointer`.
    pub(super) fn agent_screen_pointer(
        &self,
        id: &str,
        event: crate::libs::terminal_pointer::Pointer,
    ) -> Option<String> {
        self.agent.screens.pointer(id, event)
    }

    /// Wipes the AI's screens whenever the vault closes, and keeps watching.
    ///
    /// Polled and re-read on every turn, like `watch_lock_for_tunnels`: the
    /// lock signal is a token that stays cancelled for ever, so a watcher
    /// that held one would fire once and never again -- and a screen that
    /// kept one would read as locked for the rest of the session, however
    /// many times the person unlocked.
    pub(super) fn watch_lock_for_screens(&self) {
        let vault = std::sync::Arc::clone(&self.vault);
        let agent = std::sync::Arc::clone(&self.agent);
        self.runtime.spawn(async move {
            loop {
                let signal = vault
                    .lock()
                    .ok()
                    .and_then(|vault| vault.lock_signal().ok())
                    .filter(|signal| !signal.is_cancelled());
                if let Some(signal) = signal {
                    signal.cancelled().await;
                    agent.screens.vault_locked();
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        });
    }

    pub fn agent_screen_resize(&self, id: &str, cols: u16, rows: u16) {
        self.agent.screens.resize(id, cols, rows);
    }

    pub fn agent_cut(&self) {
        self.agent.cut();
    }
}
