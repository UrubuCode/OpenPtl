//! The AI's requests. The ones that organize the vault are in `manage`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::connections::{Connection, Stop, MAX_CONNECTIONS};
use super::manage::Change;
use super::questions::{AgentAnswer, QuestionKind, ASK_LIMIT};
use super::{visible_command, AgentLink};
use crate::backend::sessions::credential_of;
use crate::libs::cancel::CancelToken;
use crate::libs::models::{AgentAccess, AgentMode, ConnectionProfile, ConnectionProtocol};
use crate::libs::ssh::exec::{Captured, Ended, ExecOutput};
use crate::libs::ssh::{ConnectError, SshSession};

const DEFAULT_SECONDS: u64 = 60;
/// How long an escalation lasts when the grant had no window yet.
///
/// An hour, the same default the window offers: a permission asked for
/// one task must not outlive the afternoon.
const DEFAULT_WINDOW_SECONDS: i64 = 3600;
const MAX_SECONDS: u64 = 600;
const CONNECT_LIMIT: Duration = Duration::from_secs(30);
/// The command shows in full in the window: nobody reads more than this.
const MAX_COMMAND: usize = 8 * 1024;

const LOCKED: &str = "The OpenPtl vault is locked. Ask the user to unlock it.";
const OFF: &str = "AI access is turned off. The user turns it on in the AI page of OpenPtl.";
const NO_CONNECTION: &str = "The connection does not exist or has ended. Use connect again.";
const CANCELLED: &str = "The connection was cancelled.";
const CHANGED_HOST: &str = "This server's identity changed, which may be an attack. \
                            The user needs to connect through OpenPtl and check.";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Request {
    List,
    Connect {
        server: String,
    },
    Execute {
        connection: String,
        command: String,
        #[serde(default)]
        timeout: Option<u64>,
    },
    Disconnect {
        connection: String,
    },
    Organization,
    Change {
        change: Change,
    },
    ImportTermius,
    /// Permissions it does not hold and wants for this task.
    AskAccess {
        scopes: Vec<String>,
    },
}

/// A connected bridge.
pub(super) struct Client {
    pub id: u64,
    pub agent: String,
    pub gone: CancelToken,
    /// The public key this bridge PROVED, in hex. Never what it claimed:
    /// the handshake only reaches here after a signature over a nonce we
    /// chose, so a key copied out of a log opens nothing.
    ///
    /// Empty is impossible by construction — a bridge that does not prove
    /// a key never gets a `Client` — and the route layer relies on that,
    /// because an empty `app_key` is how it recognizes a stranger.
    pub key: String,
}

/// The text goes to the AI: it says what happened and what it can do.
pub(super) struct Refusal(pub String);

impl Refusal {
    /// The first sentence: the rest is advice for the AI, not for the user.
    pub(super) fn reason(&self) -> &str {
        self.0.split(". ").next().unwrap_or_default()
    }
}

impl From<&str> for Refusal {
    fn from(text: &str) -> Self {
        Self(text.to_string())
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self(error.to_string())
    }
}

pub(super) type Answer = Result<Value, Refusal>;

impl AgentLink {
    pub(super) async fn handle(
        &self,
        client: &Client,
        request: Request,
        call: CancelToken,
    ) -> Answer {
        match request {
            Request::List => self.list(),
            Request::Connect { server } => self.connect(client, &server, call).await,
            Request::Execute {
                connection,
                command,
                timeout,
            } => {
                let seconds = timeout.unwrap_or(DEFAULT_SECONDS).clamp(1, MAX_SECONDS);
                let limit = Duration::from_secs(seconds);
                self.execute(client, &connection, &command, limit, call)
                    .await
            }
            Request::Disconnect { connection } => {
                let found = self.connections.get(&connection, client.id);
                found.ok_or(NO_CONNECTION)?.cut.cancel();
                Ok(json!({}))
            }
            Request::Organization => self.overview(),
            Request::Change { change } => self.change(client, change, call).await,
            Request::ImportTermius => self.import_termius(client, call).await,
            Request::AskAccess { scopes } => self.ask_access(client, scopes, call).await,
        }
    }

    /// The permissions as of now and the signal that the vault locked.
    pub(super) fn gate(&self) -> Result<(AgentAccess, CancelToken), Refusal> {
        let vault = self.vault()?;
        let Ok(signal) = vault.lock_signal() else {
            return Err(LOCKED.into());
        };
        let access = vault.agent_access()?;
        if !access.enabled {
            return Err(OFF.into());
        }
        Ok((access, signal))
    }

    /// Name and id only: the address is not needed to use it.
    fn list(&self) -> Answer {
        let (access, _) = self.gate()?;
        let profiles = self.vault()?.connections_list()?;
        let servers: Vec<Value> = profiles
            .iter()
            .filter(|profile| profile.supports(ConnectionProtocol::Ssh))
            .filter(|profile| access.mode_of(&profile.id).is_some())
            .map(|profile| json!({ "id": profile.id, "name": profile.name }))
            .collect();
        Ok(json!({ "servers": servers }))
    }

    /// The profile, if it is still released. No credential.
    fn released(&self, id: &str) -> Result<(ConnectionProfile, AgentMode, CancelToken), Refusal> {
        let (access, signal) = self.gate()?;
        let profiles = self.vault()?.connections_list()?;
        let found = profiles
            .into_iter()
            .find(|profile| profile.id == id && profile.supports(ConnectionProtocol::Ssh));
        // The same answer for "does not exist" and "not released".
        match (found, access.mode_of(id)) {
            (Some(profile), Some(mode)) => Ok((profile, mode, signal)),
            _ => Err("Server not released to the AI. Use list_servers.".into()),
        }
    }

    async fn connect(&self, client: &Client, id: &str, call: CancelToken) -> Answer {
        let cut = self.cut_signal();
        let (profile, mode, vault) = self.released(id)?;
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
        let session = match self.open(client, &profile, mode, &stop).await {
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
            mode,
            free: AtomicBool::new(false),
            cut: CancelToken::new(),
            busy: Default::default(),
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
        stop: &Stop,
    ) -> Result<SshSession, Refusal> {
        let label = describe(profile);
        let ask = |kind| {
            self.questions
                .ask(kind, &label, &client.agent, &client.key, ASK_LIMIT, stop)
        };
        let free = mode == AgentMode::Free;
        ask(QuestionKind::Connect { free }).await?;
        loop {
            // Again: the permissions may have changed while the question was
            // on screen.
            self.still_released(profile, mode)?;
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
                    let allowed = self.still_released(profile, mode);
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

    /// Is it still released and the same server? The user confirmed on
    /// connecting knowing whether commands would be asked about: loosening that
    /// later requires connecting again.
    fn still_released(&self, before: &ConnectionProfile, mode: AgentMode) -> Result<(), Refusal> {
        let (now, current, _) = self.released(&before.id)?;
        let same =
            now.host == before.host && now.port == before.port && now.username == before.username;
        if !same || (current == AgentMode::Free && mode == AgentMode::Ask) {
            return Err("The user changed this server. Connect again.".into());
        }
        Ok(())
    }

    async fn execute(
        &self,
        client: &Client,
        id: &str,
        command: &str,
        limit: Duration,
        call: CancelToken,
    ) -> Answer {
        if command.trim().is_empty() {
            return Err("The command is empty.".into());
        }
        if command.len() > MAX_COMMAND {
            return Err("Command too large for the user to check. Split it into parts.".into());
        }
        // Locked or off explains more than "connection does not exist".
        let (_, vault) = self.gate()?;
        let connection = self.connections.get(id, client.id).ok_or(NO_CONNECTION)?;
        let Ok(_busy) = connection.busy.try_lock() else {
            return Err("This connection is already running a command.".into());
        };
        let server = &connection.profile.name;
        let event = self.activity.start(&vault, &client.agent, server, command);
        self.screens
            .command(id, &client.agent, &visible_command(command));
        let stop = Stop {
            call,
            access: connection.cut.clone(),
            vault,
        };
        let outcome = self
            .confirm_and_run(client, id, &connection, command, limit, &stop, event)
            .await;
        match outcome {
            Ok(output) => {
                if output.ended == Ended::Lost {
                    connection.cut.cancel();
                }
                let text = summary(&output);
                self.screens.note(id, &text);
                let shown = [output.stdout.text(), output.stderr.text()].join("\n");
                self.activity.update(event, &text, shown.trim());
                self.journal.info(format!("AI command on {server}: {text}"));
                Ok(report(&output))
            }
            Err(refusal) => {
                self.screens.note(id, refusal.reason());
                self.activity.update(event, refusal.reason(), "");
                self.journal
                    .warning(format!("AI command on {server} not executed"));
                Err(refusal)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn confirm_and_run(
        &self,
        client: &Client,
        id: &str,
        connection: &Connection,
        command: &str,
        limit: Duration,
        stop: &Stop,
        event: u64,
    ) -> Result<ExecOutput, Refusal> {
        let profile = &connection.profile;
        let (_, mode, _) = self.released(&profile.id)?;
        // The more careful of the two: tightening applies at once, loosening
        // only for whoever connects again, seeing the warning.
        let asks = mode == AgentMode::Ask || connection.mode == AgentMode::Ask;
        if asks && !connection.is_free() {
            self.screens.note(id, "Waiting for your confirmation…");
            let kind = QuestionKind::Command(command.to_string());
            let answer = self
                .questions
                .ask(
                    kind,
                    &describe(profile),
                    &client.agent,
                    &client.key,
                    ASK_LIMIT,
                    stop,
                )
                .await?;
            if answer == AgentAnswer::AllowAll {
                connection.free.store(true, Ordering::Relaxed);
            }
        }
        if let Err(refusal) = self.still_released(profile, AgentMode::Free) {
            connection.cut.cancel();
            return Err(refusal);
        }
        self.activity.update(event, "running", "");

        let halt = CancelToken::new();
        let live = |data: &[u8], error| self.screens.output(id, data, error);
        let running = connection.session.exec(command, limit, &halt, live);
        tokio::pin!(running);
        loop {
            tokio::select! {
                done = &mut running => return Ok(done?),
                () = stop.wait(), if !halt.is_cancelled() => halt.cancel(),
            }
        }
    }

    /// Permissions asked for at runtime, rather than configured ahead.
    ///
    /// The standing grant is what the person set in the window. This is
    /// the other half: an application that needs one more thing for one
    /// task can ask, and they answer once, in front of the request, with
    /// the exact words of what it reaches.
    ///
    /// Only scopes this build knows, and never one already held: asking
    /// for what it already has would put a question on screen that means
    /// nothing, which is how people learn to click yes.
    async fn ask_access(&self, client: &Client, scopes: Vec<String>, call: CancelToken) -> Answer {
        let (_, signal) = self.gate()?;
        let stop = Stop {
            call,
            access: self.cut_signal(),
            vault: signal,
        };

        let asked = crate::permissions::clean(&crate::permissions::migrate(&scopes));
        if asked.is_empty() {
            return Err(Refusal::from(
                "None of those permissions exist in this version of OpenPtl.",
            ));
        }
        let held = self.app_of(&client.key);
        let wanted: Vec<String> = asked
            .into_iter()
            .filter(|id| !held.as_ref().map(|app| app.allows(id)).unwrap_or(false))
            .collect();
        if wanted.is_empty() {
            return Ok(json!({ "granted": true, "already": true }));
        }

        let kind = QuestionKind::Scopes {
            ids: wanted.clone(),
        };
        self.questions
            .ask(kind, "", &client.agent, &client.key, ASK_LIMIT, &stop)
            .await?;

        // The answer is written against the PROVED key, never against the
        // name the application sent: that name is the one thing here a
        // hostile program would copy.
        self.grant(&client.key, &wanted)?;
        Ok(json!({ "granted": true, "scopes": wanted }))
    }

    /// Writes granted scopes, and starts the window if there is none.
    ///
    /// An escalation that left `allowed_until` at zero would make a
    /// permission asked for one task last forever, which is exactly what
    /// the window exists to stop.
    fn grant(&self, key: &str, scopes: &[String]) -> Result<(), Refusal> {
        let mut vault = self.vault()?;
        let mut app =
            vault
                .apps()?
                .find(key)
                .cloned()
                .unwrap_or_else(|| crate::libs::models::App {
                    key: key.to_string(),
                    kind: crate::libs::models::KIND_MCP.to_string(),
                    ..Default::default()
                });
        for id in scopes {
            if !app.scopes.iter().any(|held| held == id) {
                app.scopes.push(id.clone());
            }
        }
        if app.allowed_until == 0 {
            app.allowed_until = chrono::Utc::now().timestamp() + DEFAULT_WINDOW_SECONDS;
        }
        vault.app_save(app)?;
        Ok(())
    }

    fn app_of(&self, key: &str) -> Option<crate::libs::models::App> {
        self.vault().ok()?.apps().ok()?.find(key).cloned()
    }
}

pub(super) fn describe(profile: &ConnectionProfile) -> String {
    let ConnectionProfile {
        name,
        username,
        host,
        port,
        ..
    } = profile;
    format!("{name} ({username}@{host}:{port})")
}

fn summary(output: &ExecOutput) -> String {
    match (output.ended, output.exit_code) {
        (Ended::TimedOut, _) => "time limit reached; it may keep running on the server".into(),
        (Ended::Lost, _) => "connection lost; it may keep running on the server".into(),
        (Ended::Cancelled, _) => "interrupted; it may keep running on the server".into(),
        (Ended::Finished, Some(code)) => format!("finished with code {code}"),
        (Ended::Finished, None) => "finished without an exit code".into(),
    }
}

fn report(output: &ExecOutput) -> Value {
    let stream =
        |captured: &Captured| json!({ "text": captured.text(), "skipped": captured.omitted() });
    json!({
        "result": summary(output),
        "exit_code": output.exit_code,
        "output": stream(&output.stdout),
        "errors": stream(&output.stderr),
    })
}
