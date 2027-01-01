//! What an operation lacks is asked in the window instead of being refused
//! with instructions: the permission, the server, the credential.
//!
//! Nothing is granted or written without the person's click, everything is
//! checked again after it, and a no is not asked twice for a while.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::connections::Stop;
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{describe, Client, Refusal, NOT_RELEASED};
use super::AgentLink;
use crate::libs::cancel::CancelToken;
use crate::libs::models::{AppServer, ConnectionProfile, ConnectionProtocol, Pinned};

/// How long the same thing is not asked again after it was not approved.
const PAUSE: Duration = Duration::from_secs(60);

pub(super) const NOT_AGAIN: &str = "The user did not approve this a moment ago. Do not ask again: \
                                    talk to them, and try again in a minute.";
const MOVED: &str = "The user changed this server. Connect again.";
const GONE: &str = "The request was cancelled before an answer. Nothing was executed.";

/// One thing that can be asked for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Want {
    Scope(String),
    Release(String),
    Credential(String),
}

#[derive(Default)]
pub(super) struct Escalation {
    turn: tokio::sync::Mutex<()>,
    quiet: Mutex<HashMap<(String, Want), Instant>>,
}

impl Escalation {
    pub(super) async fn turn(
        &self,
        stop: &Stop,
    ) -> Result<tokio::sync::MutexGuard<'_, ()>, Refusal> {
        tokio::select! {
            biased;
            () = stop.wait() => Err(GONE.into()),
            turn = self.turn.lock() => Ok(turn),
        }
    }

    pub(super) fn is_quiet(&self, key: &str, wanted: &[Want]) -> bool {
        let mut quiet = self.quiet();
        quiet.retain(|_, until| Instant::now() < *until);
        wanted
            .iter()
            .any(|want| quiet.contains_key(&(key.to_string(), want.clone())))
    }

    pub(super) fn silence(&self, key: &str, wanted: Vec<Want>) {
        let until = Instant::now() + PAUSE;
        let mut quiet = self.quiet();
        for want in wanted {
            quiet.insert((key.to_string(), want), until);
        }
    }

    fn quiet(&self) -> MutexGuard<'_, HashMap<(String, Want), Instant>> {
        self.quiet
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }
}

impl AgentLink {
    /// Holds `scopes`, asking the person for the missing ones. A switched-off
    /// application and a locked vault are refused without a question.
    pub(super) async fn require(
        &self,
        client: &Client,
        scopes: &[&str],
        call: CancelToken,
    ) -> Result<(), Refusal> {
        let (app, _) = self.enrolled(client)?;
        if scopes.iter().all(|scope| app.allows(scope)) {
            return Ok(());
        }
        let ids = scopes.iter().map(|scope| scope.to_string()).collect();
        self.ask_access(client, ids, call).await?;
        Ok(())
    }

    /// Releases the server if the person says so. `true` when they just did.
    pub(super) async fn ensure_released(
        &self,
        client: &Client,
        id: &str,
        call: CancelToken,
    ) -> Result<bool, Refusal> {
        let (app, signal) = self.enrolled(client)?;
        let profile = self.ssh_profile(id)?;
        if app.server(id).is_some() {
            return Ok(false);
        }
        let stop = Stop {
            call,
            access: self.cut_signal(),
            vault: signal,
        };
        let _turn = self.escalation.turn(&stop).await?;
        let (app, _) = self.enrolled(client)?;
        if app.server(id).is_some() {
            return Ok(false);
        }
        let subject = vec![Want::Release(id.to_string())];
        if self.escalation.is_quiet(&client.key, &subject) {
            return Err(Refusal(format!("{NOT_AGAIN} {NOT_RELEASED}")));
        }
        let label = match app.label.trim() {
            "" => client.agent.clone(),
            label => label.to_string(),
        };
        let kind = QuestionKind::Release { app: label };
        let server = describe(&profile);
        let asked = self
            .questions
            .ask(kind, &server, &client.agent, &client.key, ASK_LIMIT, &stop)
            .await;
        if let Err(reason) = asked {
            self.escalation.silence(&client.key, subject);
            return Err(Refusal(format!("{reason} {NOT_RELEASED}")));
        }
        self.release(client, &profile)?;
        Ok(true)
    }

    /// Writes the release, if what was on screen still stands.
    fn release(&self, client: &Client, shown: &ConnectionProfile) -> Result<(), Refusal> {
        let (mut app, _) = self.grant_of(client)?;
        let now = self.ssh_profile(&shown.id)?;
        if describe(&now) != describe(shown) {
            return Err(MOVED.into());
        }
        if app.server(&now.id).is_some() {
            return Ok(());
        }
        app.servers.push(AppServer {
            connection_id: now.id.clone(),
            ask_every_command: true,
            scopes: Vec::new(),
            pinned: Pinned {
                address: now.host.clone(),
                port: now.port,
                username: now.username.clone(),
            },
        });
        self.vault()?.app_save(app)?;
        self.changes.fetch_add(1, Ordering::Relaxed);
        self.journal.info(format!(
            "The user released {} to {}",
            now.name, client.agent
        ));
        Ok(())
    }

    /// The same answer for "does not exist" and "cannot run commands".
    fn ssh_profile(&self, id: &str) -> Result<ConnectionProfile, Refusal> {
        let profiles = self.vault()?.connections_list()?;
        profiles
            .into_iter()
            .find(|profile| profile.id == id && profile.supports(ConnectionProtocol::Ssh))
            .ok_or_else(|| Refusal::from(NOT_RELEASED))
    }
}
