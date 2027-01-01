//! Opening a connection for an application. Whatever it lacks is asked in the
//! window on the way: the permission, the server and the credential.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::connections::{Connection, Stop, MAX_CONNECTIONS};
use super::questions::{QuestionKind, ASK_LIMIT};
use super::requests::{describe, Answer, Client, Refusal};
use super::AgentLink;
use crate::backend::sessions::credential_of;
use crate::libs::cancel::CancelToken;
use crate::libs::models::{AgentMode, ConnectionProfile};
use crate::libs::ssh::{ConnectError, SshSession};
use crate::permissions;

const CONNECT_LIMIT: Duration = Duration::from_secs(30);
const CANCELLED: &str = "The connection was cancelled.";
const CHANGED_HOST: &str = "This server's identity changed, which may be an attack. \
                            The user needs to connect through OpenPtl and check.";

impl AgentLink {
    pub(super) async fn connect(&self, client: &Client, id: &str, call: CancelToken) -> Answer {
        let cut = self.cut_signal();
        // Whatever is missing is asked in the window before anything opens.
        self.require(client, &[permissions::SSH_EXEC], call.clone())
            .await?;
        let approved = self.ensure_released(client, id, call.clone()).await?;
        let (profile, mode, vault) = self.released(client, id, permissions::SSH_EXEC)?;
        let Some(_reserved) = self.connections.reserve() else {
            let text = format!(
                "There are already {MAX_CONNECTIONS} connections. Close one with disconnect."
            );
            return Err(Refusal(text));
        };
        let event = self
            .activity
            .start(&vault, &client.agent, &profile.name, "Connect");
        let stop = Stop {
            call,
            access: cut.clone(),
            vault: vault.clone(),
        };
        let session = match self.open(client, &profile, mode, approved, &stop).await {
            Ok(session) => session,
            Err(refusal) => {
                self.activity.update(event, refusal.reason(), "");
                self.journal
                    .warning(format!("AI did not connect to {}", profile.name));
                return Err(refusal);
            }
        };
        let (journal, name) = (self.journal.clone(), profile.name.clone());
        journal.info(format!("AI connected to {name}: {}", client.agent));
        let connection = Connection {
            profile,
            session,
            client: client.id,
            key: client.key.clone(),
            mode,
            free: AtomicBool::new(false),
            cut: CancelToken::new(),
            busy: Default::default(),
            uploads: Default::default(),
        };
        // From here on the connection lives as long as the bridge does, not
        // just for the duration of this request.
        let until = Stop {
            call: client.gone.clone(),
            access: cut,
            vault,
        };
        // The screen opens first: the connection may be cut at the same instant.
        let id = uuid::Uuid::new_v4().to_string();
        let title = format!("AI · {}", describe(&connection.profile));
        self.screens
            .open(&id, &connection.profile.id, &title, &until.vault);
        let (screens, screen) = (Arc::clone(&self.screens), id.clone());
        let closed = move || {
            journal.info(format!("AI connection to {name} closed"));
            screens.close(&screen);
        };
        self.connections.keep(id.clone(), connection, until, closed);
        self.activity.update(event, "connected", "");
        Ok(json!({ "connection": id }))
    }

    async fn open(
        &self,
        client: &Client,
        profile: &ConnectionProfile,
        mode: AgentMode,
        approved: bool,
        stop: &Stop,
    ) -> Result<SshSession, Refusal> {
        let label = describe(profile);
        let ask = |kind| {
            self.questions
                .ask(kind, &label, &client.agent, &client.key, ASK_LIMIT, stop)
        };
        // A release just approved in the window was the yes to this connection.
        if !approved {
            let free = mode == AgentMode::Free;
            ask(QuestionKind::Connect { free }).await?;
        }
        loop {
            // Again: the permissions may have changed while the question was
            // on screen.
            self.still_released(client, profile, mode, permissions::SSH_EXEC)?;
            if self.lacks_credential(&profile.id)? {
                self.obtain_credential(client, profile, mode, stop).await?;
                continue;
            }
            let (credential, hosts) = {
                let vault = self.vault()?;
                let full = vault.profile_by_id(&profile.id)?;
                (credential_of(&vault, &full)?, vault.trusted_hosts()?)
            };
            let (host, port, user) = (&profile.host, profile.port, &profile.username);
            let opening = SshSession::connect(host, port, user, credential, &hosts);
            let opened = tokio::select! {
                biased;
                () = stop.wait() => return Err(CANCELLED.into()),
                opened = tokio::time::timeout(CONNECT_LIMIT, opening) => opened,
            };
            match opened {
                Err(_) => return Err("The server did not answer in 30 seconds.".into()),
                Ok(Ok(session)) => {
                    let allowed = self.still_released(client, profile, mode, permissions::SSH_EXEC);
                    if stop.is_set() || allowed.is_err() {
                        session.disconnect().await;
                        allowed?;
                        return Err(CANCELLED.into());
                    }
                    return Ok(session);
                }
                Ok(Err(ConnectError::HostNotTrusted(host))) if !host.changed => {
                    let fingerprint = format!("{} {}", host.key_type, host.fingerprint);
                    ask(QuestionKind::Host { fingerprint }).await?;
                    self.vault()?.trust_host(&host.presented)?;
                }
                Ok(Err(ConnectError::HostNotTrusted(_))) => return Err(CHANGED_HOST.into()),
                Ok(Err(error)) => return Err(Refusal(error.to_string())),
            }
        }
    }
}
