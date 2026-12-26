//! The AI's requests. The ones that organize the vault are in `manage`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::connections::{Connection, Stop, MAX_CONNECTIONS};
use super::files::FileAction;
use super::manage::Change;
use super::questions::{AgentAnswer, QuestionKind, ASK_LIMIT};
use super::{visible_command, AgentLink};
use crate::backend::sessions::credential_of;
use crate::libs::cancel::CancelToken;
use crate::libs::models::App;
use crate::libs::models::{AgentMode, ConnectionProfile, ConnectionProtocol};
use crate::libs::ssh::exec::{Captured, Ended, ExecOutput};
use crate::libs::ssh::{ConnectError, SshSession};
use crate::permissions;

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
/// Says WHERE and WHAT, because three different states end here.
///
/// It used to say "turned on in the AI page", and that page no longer
/// exists -- it became Applications. A refusal that names a screen the
/// person cannot find is worse than one that says nothing: they go
/// looking for a switch that is not there, which is exactly what
/// happened. And the three causes need three different fixes, so a
/// single "turned off" sends them to the wrong one two times out of
/// three.
const OFF: &str = "This application is switched off in OpenPtl. In OpenPtl, open the \
                   Applications page and turn its switch back on.";
/// Registered, switched on, and its window has run out.
const LAPSED: &str = "This application's permission window has run out. In OpenPtl, open the \
                      Applications page and this application, then choose a new window.";
/// A key nobody enrolled is not a switched-off application: it is not an
/// application at all. Sending somebody to check switches on a screen
/// that has no row to open is how an afternoon disappears.
const UNKNOWN: &str = "This application is not registered with OpenPtl. In OpenPtl, open the \
                       Applications page, choose Extensions and pick the MCP bridge: it gives a \
                       command carrying a one-time code. Register the client again with that \
                       command, which adds `--token`, and start it once.";
/// Released, and the grant does not reach what was asked.
///
/// **The id is in the sentence.** `request_access` takes scope ids, and
/// this refusal is the only place an application learns which one it is
/// short of. Naming nothing leaves it guessing, and a guess that misses
/// comes back as "none of those permissions exist" -- two refusals, and
/// neither of them the answer. `files.rs` and `src/http` already name
/// the scope; this path was the one that did not.
fn no_scope(scope: &str) -> String {
    format!(
        "This application does not hold the permission needed for that. Missing permission: \
         {scope}. Ask for it with request_access, or tick it in OpenPtl, on the Applications \
         page, in this application's Permissions tab."
    )
}
pub(super) const NO_CONNECTION: &str =
    "The connection does not exist or has ended. Use connect again.";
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
    /// SFTP on a connection already open. One variant, because the verbs
    /// share every check: the release, the scope and the question.
    Files {
        connection: String,
        #[serde(flatten)]
        action: FileAction,
    },
    /// Server to server, with the bytes never reaching the caller.
    Copy {
        from: String,
        from_path: String,
        to: String,
        to_path: String,
    },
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
#[derive(Debug)]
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
            Request::List => self.list(client),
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
            Request::Organization => self.overview(client),
            Request::Change { change } => self.change(client, change, call).await,
            Request::ImportTermius => self.import_termius(client, call).await,
            Request::Files { connection, action } => {
                self.files(client, &connection, action, call).await
            }
            Request::Copy {
                from,
                from_path,
                to,
                to_path,
            } => {
                self.copy_between(client, &from, &from_path, &to, &to_path, call)
                    .await
            }
            Request::AskAccess { scopes } => self.ask_access(client, scopes, call).await,
        }
    }

    /// This application's grant as of now, and the vault's lock signal.
    ///
    /// **Read from `apps.bin`, by the key the channel proved.** It used
    /// to come from `agent_access.bin`, which the Applications screen
    /// kept in step by projecting onto it -- two files holding the same
    /// truth, and the projection only ran when somebody saved the
    /// editor. Worse, it set `enabled` only for an application holding
    /// `connections.ssh.exec`, so a grant covering files alone was
    /// written out as switched off and every request was refused with a
    /// message about switches that were all in the right position.
    ///
    /// Each state gets its own refusal. One message covering four
    /// causes sends the person to the wrong fix three times out of
    /// four, and that is not a smaller failure than no message.
    pub(super) fn grant_of(&self, client: &Client) -> Result<(App, CancelToken), Refusal> {
        let (app, signal) = self.enrolled(client)?;
        if !app.active() {
            return Err(LAPSED.into());
        }
        Ok((app, signal))
    }

    /// Registered and switched on, whether or not its window has run out.
    ///
    /// **Only `ask_access` may use this.** Everything an application
    /// actually does goes through `grant_of`, which adds the window.
    ///
    /// The split exists because asking for a window was itself behind
    /// the window: `ask_access` called `grant_of`, so a lapsed
    /// application was refused with `LAPSED` -- the one route that
    /// renews access was locked behind having unexpired access. The
    /// pairing was still good and the grant was still written; only the
    /// clock had run out, and the way out was to pair the bridge again,
    /// which is a cost with nothing bought.
    ///
    /// The switch is NOT relaxed here. A lapsed window is a clock that
    /// ran out; a switch that is off is the person saying no, and a
    /// program that could raise a dialog after being switched off is
    /// exactly the nagging this layer exists to stop.
    pub(super) fn enrolled(&self, client: &Client) -> Result<(App, CancelToken), Refusal> {
        let vault = self.vault()?;
        let Ok(signal) = vault.lock_signal() else {
            return Err(LOCKED.into());
        };
        let found = vault.apps()?.find(&client.key).cloned();
        drop(vault);

        let app = found.ok_or_else(|| Refusal::from(UNKNOWN))?;
        if !app.enabled {
            return Err(OFF.into());
        }
        Ok((app, signal))
    }

    /// Name and id only: the address is not needed to use it.
    fn list(&self, client: &Client) -> Answer {
        let (app, _) = self.grant_of(client)?;
        let profiles = self.vault()?.connections_list()?;
        let mut exist = 0usize;
        let mut servers: Vec<Value> = Vec::new();
        for profile in &profiles {
            let ssh = profile.supports(ConnectionProtocol::Ssh);
            let sftp = profile.supports(ConnectionProtocol::Sftp);
            // SFTP-only used to be invisible here, from when running a
            // command was the only thing an application could do. With
            // typed file verbs it is a server like any other, and leaving
            // it out means a connection the person released simply never
            // appears -- which reads to them as the release not working.
            if !ssh && !sftp {
                continue;
            }
            exist += 1;
            if app.server(&profile.id).is_some() {
                let mut protocols: Vec<&str> = Vec::new();
                if ssh {
                    protocols.push("ssh");
                }
                if sftp {
                    protocols.push("sftp");
                }
                servers.push(json!({
                    "id": profile.id,
                    "name": profile.name,
                    "protocols": protocols,
                }));
            }
        }
        // How many exist, never WHICH. Without this the answer to "there
        // are none" and "there are six and none is yours" is the same
        // empty list, so the AI tells the person their server does not
        // exist when what it needs to say is that it was not released.
        // The count is a far smaller thing to hand an application the
        // person already approved than the names would be.
        // Whether the grant does anything over a connection AT ALL.
        //
        // Releasing a server and holding no scope over it are two
        // separate blockers, and this answer used to show only the
        // first. So the person released the connections, the list
        // filled, and `connect` refused anyway for the other reason --
        // the release reading to them as broken. The window already
        // tells them this with `touches_a_connection`; the channel owes
        // the application the same fact, before it tries and fails.
        Ok(json!({
            "servers": servers,
            "connections_in_vault": exist,
            "grant_touches_connections": permissions::touches_a_connection(&app.scopes),
        }))
    }

    /// The profile, if it is still released **and** the grant reaches
    /// `scope` on it. No credential.
    ///
    /// The scope is checked here and not only in the typed file verbs.
    /// `handle` used to dispatch without ever looking the key up, so
    /// listing, connecting and running a command needed no permission
    /// at all: whatever was ticked in the window decided nothing, and
    /// the Permissions tab was decoration for everything but files.
    fn released(
        &self,
        client: &Client,
        id: &str,
        scope: &str,
    ) -> Result<(ConnectionProfile, AgentMode, CancelToken), Refusal> {
        let (app, signal) = self.grant_of(client)?;
        let profiles = self.vault()?.connections_list()?;
        let found = profiles
            .into_iter()
            .find(|profile| profile.id == id && profile.supports(ConnectionProtocol::Ssh));
        // The same answer for "does not exist" and "not released": which
        // of the two it is would tell an application about a connection
        // nobody released to it.
        let (Some(profile), Some(server)) = (found, app.server(id)) else {
            return Err("Server not released to this application. Use list_servers.".into());
        };
        if !app.may(id, scope) {
            return Err(Refusal(no_scope(scope)));
        }
        let mode = if server.ask_every_command {
            AgentMode::Ask
        } else {
            AgentMode::Free
        };
        Ok((profile, mode, signal))
    }

    async fn connect(&self, client: &Client, id: &str, call: CancelToken) -> Answer {
        let cut = self.cut_signal();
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
            self.still_released(client, profile, mode, permissions::SSH_EXEC)?;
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

    /// Is it still released and the same server? The user confirmed on
    /// connecting knowing whether commands would be asked about: loosening that
    /// later requires connecting again.
    pub(super) fn still_released(
        &self,
        client: &Client,
        before: &ConnectionProfile,
        mode: AgentMode,
        scope: &str,
    ) -> Result<(), Refusal> {
        let (now, current, _) = self.released(client, &before.id, scope)?;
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
        let (_, vault) = self.grant_of(client)?;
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
        let (_, mode, _) = self.released(client, &profile.id, permissions::SSH_EXEC)?;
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
        if let Err(refusal) =
            self.still_released(client, profile, AgentMode::Free, permissions::SSH_EXEC)
        {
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
