//! Synchronization operations exposed to the interface.
//!
//! A round is always: download what is missing, apply it locally, upload the
//! queue and, if the log has grown too large, compact. The vault is only
//! touched on the thread that makes the call, never inside the async task, so
//! the lock is not held during network I/O.

/// Private repository suggested for the vault.
const GITHUB_NEW_REPOSITORY_URL: &str =
    "https://github.com/new?name=openptl-vault&visibility=private";
/// Where the user types the device flow code.
const GITHUB_DEVICE_URL: &str = "https://github.com/login/device";

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::constants::REMOTE_COMPACTION_THRESHOLD;
use crate::libs::cancel::CancelToken;
use crate::libs::journal::Journal;
use crate::libs::models::{AuthServer, SyncDestination, SyncLoggedUser, SyncTarget};
use crate::libs::models::{BackendMessage, SyncState};
use crate::libs::sync::{fetch_official_servers, Reporter, SyncManager};
use crate::libs::vault::SyncSession;

/// One round at a time. A request during a round sets `SYNC_RERUN` instead of
/// creating another task with a context that may go stale.
static SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
/// When the last round finished without error, in Unix seconds; zero, never.
static LAST_SYNC_OK: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static SYNC_RERUN: AtomicBool = AtomicBool::new(false);

impl Backend {
    pub fn sync_reporter(&self) -> Reporter {
        self.sync_reporter.clone()
    }

    /// Account connected at the destination the open vault uses.
    pub fn sync_user(&self) -> Option<SyncLoggedUser> {
        crate::libs::sync::logged_user_at(self.sync_target().destination)
    }

    /// Synchronization destination of the open vault. Locked, or with no
    /// stored choice, it is Drive.
    pub fn sync_target(&self) -> SyncTarget {
        self.vault()
            .and_then(|vault| vault.sync_target())
            .unwrap_or_default()
    }

    /// Chooses the open vault's destination: Drive or GitHub and, on GitHub,
    /// which repository when the installation grants more than one.
    pub fn set_sync_target(&self, target: SyncTarget) -> Result<()> {
        self.vault()?.set_sync_target(target)
    }

    /// Installation page of the GitHub app on the vault's repository.
    /// `None` while the app has not been registered.
    pub fn github_install_url(&self) -> Option<&'static str> {
        crate::libs::sync::github_install_url()
    }

    /// Opens in the browser a GitHub page tied to synchronization.
    ///
    /// `kind` is `new-repository` (create the private repository), `install`
    /// (install the app on it) or `device` (confirm the login code). Only
    /// GitHub's own addresses leave from here.
    pub fn open_github_page(&self, kind: &str) -> Result<()> {
        let url = match kind {
            "new-repository" => GITHUB_NEW_REPOSITORY_URL.to_owned(),
            "install" => self
                .github_install_url()
                .ok_or_else(|| anyhow!("The GitHub app has not been registered yet"))?
                .to_owned(),
            "device" => self
                .sync_reporter
                .state()
                .and_then(|state| state.verification_url)
                .filter(|url| url.starts_with("https://github.com/"))
                .unwrap_or_else(|| GITHUB_DEVICE_URL.to_owned()),
            other => return Err(anyhow!("Unknown GitHub page: {other}")),
        };
        crate::libs::sync::open_login_url(&url)
    }

    /// Fetches the official server list, merges it with the local one and
    /// opens the browser on the chosen server.
    ///
    /// The lookup happens on every login so that a change of address or of
    /// `client_id` arrives without an application update. Failing there does
    /// not block the login: we go on with what the vault already knows.
    ///
    /// GitHub has no intermediate server: the login is the device flow, and
    /// the code to confirm reaches the interface through the `reporter`.
    pub fn sync_login(&self) {
        if self.sync_target().destination == SyncDestination::GitHub {
            return self.github_login();
        }

        let sync = Arc::clone(&self.sync);
        let vault = Arc::clone(&self.vault);
        let reporter = self.sync_reporter.clone();
        // A fresh token on every login: an earlier cancellation cannot bring
        // down the next login before it starts.
        let login_cancel = self.reset_login_cancel();
        let journal = self.journal();
        journal.info("Google Drive login started");

        self.runtime.spawn(async move {
            if let Ok(servers) = fetch_official_servers().await {
                if let Ok(mut vault) = vault.lock() {
                    let _ = vault.merge_remote_servers(servers);
                }
            }

            let selected = {
                let Ok(vault) = vault.lock() else {
                    return;
                };
                vault.selected_auth_server().ok()
            };
            let Some(server) = selected else {
                report_failure(
                    &reporter,
                    &journal,
                    Some(anyhow!("No authentication server chosen")),
                );
                return;
            };

            let outcome = sync
                .lock()
                .await
                .google_login(
                    &login_cancel,
                    &reporter,
                    &server.address,
                    server.client_id.clone(),
                )
                .await;
            report_failure(&reporter, &journal, outcome.err());
        });
    }

    fn github_login(&self) {
        let sync = Arc::clone(&self.sync);
        let reporter = self.sync_reporter.clone();
        let login_cancel = self.reset_login_cancel();
        let journal = self.journal();
        journal.info("GitHub login started");

        self.runtime.spawn(async move {
            let outcome = sync
                .lock()
                .await
                .github_login(&login_cancel, &reporter)
                .await;
            report_failure(&reporter, &journal, outcome.err());
        });
    }

    /// Full round: receive, apply, upload and compact.
    ///
    /// Single-flight: one round at a time, and a request that arrives during
    /// a round schedules the next one instead of queueing another task.
    /// Queueing was what let an old round, holding another vault's context,
    /// wake up after the switch.
    pub fn sync_now(&self) {
        self.journal().info("Synchronization started");
        if SYNC_RUNNING.swap(true, Ordering::SeqCst) {
            SYNC_RERUN.store(true, Ordering::SeqCst);
            return;
        }

        // Only Drive goes through the auth server; GitHub renews on its own.
        let target = self.sync_target();
        let servers = match target.destination {
            SyncDestination::Drive => self.sync_servers(),
            SyncDestination::GitHub => Ok((String::new(), Vec::new())),
        };
        let Ok((address, fallbacks)) = servers else {
            SYNC_RUNNING.store(false, Ordering::SeqCst);
            return;
        };
        let route = Route {
            target,
            address,
            fallbacks,
        };
        // The session proves ownership of this unlocked vault; every return to
        // it during the round is checked against it.
        let Ok(session) = self.begin_sync() else {
            SYNC_RUNNING.store(false, Ordering::SeqCst);
            return;
        };

        let sync = Arc::clone(&self.sync);
        let vault = Arc::clone(&self.vault);
        let reporter = self.sync_reporter.clone();
        let journal = self.journal();

        self.runtime.spawn(async move {
            let mut session = session;
            loop {
                let outcome =
                    run_round(&sync, &vault, &reporter, &journal, session, route.clone()).await;
                if let Err(error) = outcome {
                    report_failure(&reporter, &journal, Some(error));
                } else {
                    reporter.clear_progress();
                    LAST_SYNC_OK.store(chrono::Local::now().timestamp(), Ordering::SeqCst);
                    journal.info("Synchronization finished");
                }

                // A request made DURING the round has to run now. The flag used
                // to be cleared and discarded: the user's click in the middle of
                // a sync simply never happened.
                if !SYNC_RERUN.swap(false, Ordering::SeqCst) {
                    break;
                }

                // New session: the previous one was consumed, and the vault may
                // have been locked or switched while the round ran. The
                // destination is read again too: if the current vault uses
                // another, this task stops instead of taking one vault to the
                // previous one's destination.
                let next = vault.lock().ok().and_then(|vault| {
                    let target = vault.sync_target().ok()?;
                    Some((vault.begin_sync().ok()?, target))
                });
                match next {
                    Some((value, target)) if target == route.target => session = value,
                    _ => break,
                }
            }
            SYNC_RUNNING.store(false, Ordering::SeqCst);
        });
    }

    /// Kept as interface shortcuts: both trigger the full round, because with
    /// a mutation log, uploading without receiving would leave the device
    /// publishing over a state it does not know.
    pub fn sync_push(&self) {
        self.sync_now();
    }

    pub fn sync_pull(&self) {
        self.sync_now();
    }

    /// A new login token, cancelling the previous one if still alive.
    ///
    /// Kept in the `Backend` because the login holds the `SyncManager` mutex
    /// until the browser answers: cancelling from inside it would deadlock.
    fn reset_login_cancel(&self) -> CancelToken {
        let fresh = CancelToken::new();
        if let Ok(mut slot) = self.login_cancel.lock() {
            slot.cancel();
            *slot = fresh.clone();
        }
        fresh
    }

    /// Cancels the round in flight. The progress bar is NOT cleared here: the
    /// end of the round clears it, or the interface would release the buttons
    /// while the round still runs.
    pub fn sync_cancel(&self) {
        if let Ok(mut vault) = self.vault.lock() {
            vault.cancel_sync();
        }
        if let Ok(slot) = self.login_cancel.lock() {
            slot.cancel();
        }
        self.sync_reporter
            .status(crate::libs::sync::cancelled_sync_state());
    }

    /// Signs out of the account at the destination in use. The other
    /// destination's session stays: another vault may depend on it.
    pub fn sync_logout(&self) {
        crate::libs::sync::clear_local_auth_at(self.sync_target().destination);
        self.sync_reporter.clear_progress();
    }

    /// Refreshes the server list from the official repository.
    pub fn refresh_auth_servers<F>(&self, on_done: F)
    where
        F: FnOnce(Result<Vec<AuthServer>>) + Send + 'static,
    {
        let vault = Arc::clone(&self.vault);
        self.runtime.spawn(async move {
            let fetched = fetch_official_servers().await;
            let outcome = match fetched {
                Ok(servers) => {
                    let mut guard = match vault.lock() {
                        Ok(guard) => guard,
                        Err(_) => return on_done(Err(anyhow!("vault_unavailable"))),
                    };
                    guard
                        .merge_remote_servers(servers)
                        .and_then(|()| guard.auth_servers_list())
                }
                Err(error) => Err(error),
            };
            on_done(outcome);
        });
    }

    /// Address of the chosen auth server, plus the others as fallbacks.
    fn sync_servers(&self) -> Result<(String, Vec<String>)> {
        let vault = self.vault()?;
        let selected = vault.selected_auth_server()?;
        let fallbacks = vault
            .auth_servers_list()?
            .into_iter()
            .map(|server| server.address)
            .filter(|address| *address != selected.address)
            .collect();
        Ok((selected.address, fallbacks))
    }

    /// Opens the session proving ownership of the unlocked vault this round.
    fn begin_sync(&self) -> Result<SyncSession> {
        self.vault()?.begin_sync()
    }
}

/// Closes a step that failed: records it in the journal and shows the error.
///
/// The error goes out as state, not as progress. As progress, the interface
/// thought the step was still running and left the buttons locked.
fn report_failure(reporter: &Reporter, journal: &Journal, error: Option<anyhow::Error>) {
    reporter.clear_progress();
    let Some(error) = error else {
        return;
    };
    let text = format!("{error}");
    journal.error(format!("Synchronization: {text}"));
    reporter.status(SyncState {
        connected: false,
        status: "error".to_string(),
        message: BackendMessage::from(text),
        last_sync_at: None,
        pending_user_code: None,
        verification_url: None,
    });
}

/// What the round goes through: the vault's destination and, on Drive, the
/// auth servers that renew the token.
#[derive(Clone)]
struct Route {
    target: SyncTarget,
    address: String,
    fallbacks: Vec<String>,
}

/// One round, start to finish.
///
/// Extracted from `sync_now` so every step can use `?`: the previous version
/// discarded the result of `mark_files_seen`, `confirm_pushed` and
/// `adopt_compaction` with `let _`, and the round ended "successfully" even
/// when the journal had not been written.
async fn run_round(
    sync: &tokio::sync::Mutex<SyncManager>,
    vault: &std::sync::Mutex<crate::libs::vault::VaultManager>,
    reporter: &Reporter,
    journal: &crate::libs::journal::Journal,
    session: SyncSession,
    route: Route,
) -> Result<()> {
    let mut manager = sync.lock().await;
    manager.use_target(route.target);
    manager.use_servers(route.address, route.fallbacks);

    let cursor = with_vault(vault, |vault| vault.sync_cursor(&session))?;

    let fetched = manager
        .fetch_remote(
            reporter,
            &session.key,
            &session.vault_id,
            &session.cancel,
            &cursor.seen,
        )
        .await?;

    // Apply before uploading: what arrived may change what the local queue
    // is still about to publish. All in one section, under the lock, with no
    // `await`.
    let pending = with_vault(vault, |vault| {
        vault.ingest_remote(&session, &fetched.batches, fetched.snapshots)?;
        vault.quarantine_files(&session, &fetched.unreadable)?;
        vault.pending_batches(&session)
    })?;

    // A gap does not block: the CRDT is commutative and what arrived out of
    // order is already applied. But the user needs to know the destination
    // stopped delivering changes from some device -- silently, that looks
    // like convergence.
    let gaps = with_vault(vault, |vault| vault.sync_gaps(&session))?;
    for (device, missing_from) in gaps {
        journal.warning(format!(
            "The remote destination did not deliver change {} from device {}",
            missing_from, device
        ));
    }

    if !pending.is_empty() {
        let target = manager
            .begin_push(&session.vault_id, &session.header)
            .await?;
        let total = pending.len();
        report_upload_progress(reporter, 0, total);

        // One batch at a time, confirming right after the upload. Confirming
        // all at the end made a failure in the middle lose the earlier
        // confirmations, so those went up duplicated in the next round.
        for (index, batch) in pending.iter().enumerate() {
            let file_id = manager
                .push_one(
                    &target,
                    &session.key,
                    &session.vault_id,
                    &session.cancel,
                    batch,
                )
                .await?;
            let mutation_id = batch.mutation_id;
            with_vault(vault, |vault| {
                vault.confirm_pushed(&session, mutation_id, &file_id)
            })?;
            report_upload_progress(reporter, index + 1, total);
        }
    }
    // Newly switched destination: batches confirmed at the previous one left
    // the queue, so only a snapshot carries what this device has.
    let needs_seed = with_vault(vault, |vault| {
        vault.authorize(&session)?;
        vault.sync_needs_seed()
    })?;
    let total_remote = fetched.remote_batch_count + pending.len();
    if needs_seed || total_remote >= REMOTE_COMPACTION_THRESHOLD {
        // Cursor read again AFTER applying: `seen` is the list of Drive files
        // this device absorbed, and that is all compaction may delete.
        let (snapshot, absorbed) = with_vault(vault, |vault| {
            let snapshot = vault.snapshot_for_compaction(&session)?;
            let cursor = vault.sync_cursor(&session)?;
            Ok((snapshot, cursor.seen))
        })?;
        let file_id = manager
            .compact(
                reporter,
                &session.key,
                &session.vault_id,
                &session.cancel,
                &snapshot,
                &absorbed,
            )
            .await?;
        with_vault(vault, |vault| {
            vault.adopt_compaction(&session, &snapshot, &file_id)?;
            vault.mark_sync_seeded()
        })?;
    }

    Ok(())
}

/// Enters the vault for a short, synchronous operation.
///
/// The lock never crosses an `await`: the network runs outside it.
fn with_vault<T>(
    vault: &std::sync::Mutex<crate::libs::vault::VaultManager>,
    apply: impl FnOnce(&mut crate::libs::vault::VaultManager) -> Result<T>,
) -> Result<T> {
    let mut guard = vault
        .lock()
        .map_err(|_| anyhow!("Vault state became inconsistent"))?;
    apply(&mut guard)
}

/// Upload progress. The sync layer has its own private `report_progress`;
/// here the upload loop lives in the facade, so it needs its own.
fn report_upload_progress(reporter: &Reporter, done: usize, total: usize) {
    reporter.progress("uploading", done.min(total) as u32, total as u32);
}

/// A round is in progress. The automatic one does not fire on top of it.
pub(super) fn sync_running() -> bool {
    SYNC_RUNNING.load(Ordering::SeqCst)
}

/// When this process's last round finished successfully.
pub(super) fn last_sync_ok() -> Option<i64> {
    Some(LAST_SYNC_OK.load(Ordering::SeqCst)).filter(|at| *at > 0)
}
