//! Opening a session, step by step, and retrying on the same session.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use super::sessions::{credential_of, open_shell_for, pending_challenges};
use super::sessions::{OpenSession, SessionState};
use super::Backend;
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionOptions, ConnectionProfile, ConnectionProtocol, ProxyKind};
use crate::libs::ssh::progress::{Progress, Said, Stage, Step};
use crate::libs::ssh::proxy::{self, Hop};
use crate::libs::ssh::{ConnectError, Credential, SessionSettings, SshSession, Target};

/// A connection that has not opened yet, or that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectView {
    pub session: String,
    pub label: String,
    pub stage: Stage,
    pub steps: Vec<Step>,
    /// Why it stopped.
    pub failure: Option<String>,
    /// Waiting for the user to check the server.
    pub waiting: bool,
}

impl ConnectView {
    /// What to check, depending on where it stopped.
    pub fn hint(&self) -> &'static str {
        match self.stage {
            _ if self.failure.is_none() => "",
            Stage::Credential => "Edit the connection and fill in what is missing.",
            Stage::Reach => {
                "Check the address and the port. If the server only answers over a VPN or \
                 has a firewall, check that this computer can reach it."
            }
            Stage::Identity => {
                "Check with whoever looks after the server. Accepted identities are kept in Known Hosts."
            }
            Stage::Enter => "Check the user and the password or key chosen for the connection.",
            Stage::Open => {
                "Access worked, but the server did not open a session for this user."
            }
        }
    }

    /// To send to whoever is helping.
    pub fn log(&self) -> String {
        let steps = self.steps.iter();
        let mut lines: Vec<_> = steps.map(|s| format!("{}  {}", s.time, s.text)).collect();
        lines.insert(0, self.label.clone());
        lines.extend(self.failure.clone());
        lines.join("\n")
    }
}

/// Everything one connection attempt needs.
///
/// A named struct and not a tuple of five: at the call site the fields are
/// read by name, so adding a sixth does not silently shift the meaning of
/// the ones already there.
struct Access {
    profile: ConnectionProfile,
    credential: Credential,
    hosts: Vec<TrustedHost>,
    options: ConnectionOptions,
    jumps: Vec<Hop>,
}

impl Backend {
    /// Opens a session WITHOUT blocking.
    ///
    /// Returns the id right away, so the interface can create the block. The
    /// rest goes on in the background, and every failure shows in the block:
    /// before, a missing password was returned as an error that no screen
    /// showed, and the click looked dead.
    pub fn session_open(&self, profile_id: &str, browse_only: bool) -> Result<String> {
        let profile = self.connection(profile_id)?;
        let id = uuid::Uuid::now_v7().to_string();
        let session = OpenSession {
            mouse: Mutex::new(crate::libs::terminal_mouse::MouseEncoder::default()),
            profile_id: profile.id.clone(),
            label: format!("{}@{}", profile.username, profile.host),
            connected_at: chrono::Utc::now().format("%H:%M:%S").to_string(),
            state: SessionState::Connecting,
            // The click decides, not the profile: the same profile usually
            // supports both, and "Open files" has to open files.
            browse: browse_only || !profile.supports(ConnectionProtocol::Ssh),
            size: (80, 24),
            progress: Arc::default(),
            emulator: Arc::new(Mutex::new(crate::libs::terminal::Emulator::new(80, 24))),
        };
        self.sessions
            .lock()
            .map_err(|_| anyhow!("Session state became inconsistent"))?
            .insert(id.clone(), session);
        self.session_start(&id);
        Ok(id)
    }

    /// Again, in the same block and with what the connection has now.
    pub fn session_retry(&self, id: &str) {
        let ready = self.sessions.lock().is_ok_and(|mut sessions| {
            let Some(session) = sessions.get_mut(id) else {
                return false;
            };
            let stopped = matches!(
                session.state,
                SessionState::Failed(_) | SessionState::AwaitingHost(_)
            );
            if stopped {
                session.state = SessionState::Connecting;
                session.progress = Arc::default();
            }
            stopped
        });
        if ready {
            self.session_start(id);
        }
    }

    /// The user did not confirm the server.
    pub fn session_refuse_host(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get_mut(id) {
                let text = "You did not confirm the server's identity.";
                session.state = SessionState::Failed(text.into());
            }
        }
        self.redraw.notify();
    }

    /// The connections that have not opened yet.
    pub fn connecting(&self) -> Vec<ConnectView> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut views: Vec<_> = sessions
            .iter()
            .filter_map(|(id, session)| {
                let (failure, waiting) = match &session.state {
                    SessionState::Connecting => (None, false),
                    SessionState::AwaitingHost(_) => (None, true),
                    SessionState::Failed(reason) => (Some(reason.clone()), false),
                    SessionState::Open(_) | SessionState::Browsing(_) => return None,
                };
                let progress = session.progress.lock().ok()?.clone();
                Some(ConnectView {
                    session: id.clone(),
                    label: session.label.clone(),
                    stage: progress.stage,
                    steps: progress.steps,
                    failure,
                    waiting,
                })
            })
            .collect();
        views.sort_by(|a, b| a.session.cmp(&b.session));
        views
    }

    /// Everything one connection attempt needs, read from the vault in one
    /// go so the lock is taken once and nothing can change under the attempt
    /// halfway through.
    fn session_access(&self, profile_id: &str) -> Result<Access> {
        let vault = self.vault()?;
        let profile = vault.profile_by_id(profile_id)?;
        if profile.username.is_empty() {
            return Err(anyhow!("This connection has no user"));
        }
        let credential = credential_of(&vault, &profile)?;
        // Settings are read with the profile: a failure to read them must not
        // become a connection with no settings, which would quietly drop a
        // jump host or a narrowed algorithm list the person asked for.
        let options = vault.connection_options(profile_id)?;
        let jumps = jump_hops(&vault, profile_id)?;
        Ok(Access {
            profile,
            credential,
            hosts: vault.trusted_hosts()?,
            options,
            jumps,
        })
    }

    fn session_start(&self, id: &str) {
        let Some((profile_id, browse, progress, emulator)) =
            self.sessions.lock().ok().and_then(|sessions| {
                let session = sessions.get(id)?;
                Some((
                    session.profile_id.clone(),
                    session.browse,
                    Arc::clone(&session.progress),
                    Arc::clone(&session.emulator),
                ))
            })
        else {
            return;
        };
        let (journal, redraw) = (self.journal(), self.redraw.clone());
        let report = report_to(progress, journal.clone(), redraw.clone());
        report(
            Stage::Credential,
            Said::tr("Reading the credential from the vault"),
        );

        let sessions = Arc::clone(&self.sessions);
        let finishing = id.to_string();
        let (failed, finished) = (journal.clone(), redraw.clone());
        let finish = move |state: SessionState| {
            if let SessionState::Failed(reason) = &state {
                failed.error(format!("Connection failed: {reason}"));
            }
            if let Ok(mut sessions) = sessions.lock() {
                if let Some(session) = sessions.get_mut(&finishing) {
                    session.state = state;
                }
            }
            finished.notify();
            finishing
        };

        let Access {
            profile,
            credential,
            hosts,
            options,
            jumps,
        } = match self.session_access(&profile_id) {
            Ok(access) => access,
            Err(error) => {
                finish(SessionState::Failed(error.to_string()));
                return;
            }
        };
        let label = format!("{}@{}", profile.username, profile.host);
        let sessions = Arc::clone(&self.sessions);
        let opening = id.to_string();
        if let Ok(mut sessions) = sessions.lock() {
            // The user may have changed the connection before trying again.
            if let Some(session) = sessions.get_mut(&opening) {
                session.label = label.clone();
            }
        }

        self.runtime.spawn(async move {
            let (host, port) = (&profile.host, profile.port);
            let user = &profile.username;
            let target = Target {
                host,
                port,
                username: user,
            };
            let settings = session_settings(&options, &profile);
            let connecting = SshSession::connect_routed(
                target, credential, &hosts, &options, settings, jumps, &report,
            );
            let mut challenge = None;
            let next = match connecting.await {
                Ok(session) if browse => {
                    report(Stage::Open, Said::tr("Opening the files"));
                    SessionState::Browsing(Arc::new(session))
                }
                Ok(session) => {
                    report(Stage::Open, Said::tr("Opening the terminal"));
                    let size = sessions
                        .lock()
                        .ok()
                        .and_then(|sessions| sessions.get(&opening).map(|s| s.size))
                        .unwrap_or((80, 24));
                    match open_shell_for(session, emulator, redraw.clone(), size).await {
                        Ok(live) => {
                            journal.info(format!("Session opened with {label}"));
                            SessionState::Open(Box::new(live))
                        }
                        Err(error) => {
                            SessionState::Failed(format!("Failed to open the shell: {error}"))
                        }
                    }
                }
                Err(ConnectError::HostNotTrusted(detail)) => {
                    let text = match detail.changed {
                        true => "This server's identity CHANGED",
                        false => "New server: check its identity",
                    };
                    report(Stage::Identity, Said::tr(text));
                    challenge = Some(*detail);
                    SessionState::AwaitingHost(text.into())
                }
                Err(error) => SessionState::Failed(error.to_string()),
            };
            let id = finish(next);

            // The server's platform, after the session is already up. Only
            // now: a `cat` before that would delay opening for the sake of an
            // icon, and the user expects to see the terminal, not decoration.
            sniff_platform(&sessions, &id, &profile_id, redraw.clone()).await;

            if let Some(detail) = challenge {
                if let Ok(mut slot) = pending_challenges().lock() {
                    slot.push((id, detail));
                }
                // Again, now with the question in the queue.
                report(Stage::Identity, Said::tr("Waiting for your confirmation"));
            }
        });
    }
}

/// What the session does once up.
///
/// The start directory is the profile's `remote_path` and nothing else. That
/// field had been stored for a long time and read by no one, which is the
/// defect being fixed here; giving the settings a second field for the same
/// thing would have replaced one confusion with a worse one.
fn session_settings(options: &ConnectionOptions, profile: &ConnectionProfile) -> SessionSettings {
    let start = profile.remote_path.clone().unwrap_or_default();
    SessionSettings {
        terminal_type: options.terminal_type.clone(),
        environment: options
            .environment
            .iter()
            .filter(|variable| !variable.name.trim().is_empty())
            .map(|variable| (variable.name.trim().to_string(), variable.value.clone()))
            .collect(),
        command_on_connect: options.command_on_connect.clone(),
        start_directory: start,
    }
}

/// Stores the step, notifies the screen and leaves it in the log.
fn report_to(
    progress: Arc<Mutex<Progress>>,
    journal: crate::libs::journal::Journal,
    redraw: super::sessions::Redraw,
) -> impl Fn(Stage, Said) + Send + Sync + 'static {
    move |stage, said| {
        journal.info(said.logged);
        if let Ok(mut progress) = progress.lock() {
            progress.add(stage, said.shown);
        }
        redraw.notify();
    }
}

/// Asks the server which system it runs and stores the answer.
///
/// Off the connection path: if it fails, takes long or the server cannot
/// answer, the session carries on unchanged. Not knowing the platform is a
/// legitimate result, and an icon does not justify risking a connection that
/// works.
async fn sniff_platform(
    sessions: &super::sessions::SharedSessions,
    session_id: &str,
    profile_id: &str,
    redraw: super::sessions::Redraw,
) {
    // This connection is already known: asking again on every open would
    // spend one command per connection to confirm what does not change.
    if !crate::libs::platform::store::get(profile_id).is_empty() {
        return;
    }

    let live = sessions.lock().ok().and_then(|sessions| {
        sessions.get(session_id).and_then(|open| match &open.state {
            SessionState::Open(live) => Some(Arc::clone(&live.session)),
            SessionState::Browsing(session) => Some(Arc::clone(session)),
            _ => None,
        })
    });

    let Some(session) = live else {
        return;
    };

    let found = session.detect_platform().await;
    if found.is_empty() {
        return;
    }

    crate::libs::platform::store::remember(profile_id, &found);
    redraw.notify();
}

/// The jump connections `profile_id` goes through, each read with its OWN
/// credential and settings — nothing of the connection being opened is lent
/// to them. Empty when the connection does not jump.
///
/// The chain is walked with a limit and a memory of where it has been: the
/// vault may hold a loop that arrived by sync, and following it blindly would
/// never finish.
fn jump_hops(vault: &crate::libs::vault::VaultManager, profile_id: &str) -> Result<Vec<Hop>> {
    let ids = proxy::chain(profile_id, |id| {
        let options = vault.connection_options(id)?;
        if options.proxy.kind != ProxyKind::Jump {
            return Ok(None);
        }
        match options.proxy.connection_id.trim() {
            "" => Err(anyhow!(
                "A jump host was chosen but no connection was picked for it"
            )),
            next => Ok(Some(next.to_string())),
        }
    })?;
    ids.iter()
        .map(|id| {
            let profile = vault
                .profile_by_id(id)
                .map_err(|_| anyhow!("A jump host of this connection no longer exists"))?;
            let label = format!("{}@{}", profile.username, profile.host);
            if profile.username.is_empty() {
                return Err(anyhow!("The jump host {label} has no user"));
            }
            let credential = credential_of(vault, &profile)
                .map_err(|error| anyhow!("The jump host {label}: {error}"))?;
            Ok(Hop {
                label,
                host: profile.host.clone(),
                port: profile.port,
                username: profile.username.clone(),
                credential,
                options: vault.connection_options(id)?,
            })
        })
        .collect()
}
