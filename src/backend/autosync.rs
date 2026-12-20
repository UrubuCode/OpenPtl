//! Automatic synchronization of the open vault.
//!
//! The interface calls `auto_sync_tick` on a timer; the decision of when to
//! run lives here. Running again is safe: batches are immutable and
//! convergence comes from the logical clock, not from how many times the
//! round has passed.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Backend;

/// Interval between rounds with the vault open and an account connected.
const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Wait after a round that failed: the same permission error every minute
/// would only fill the journal.
const AUTO_SYNC_BACKOFF: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Schedule {
    /// The vault was open at the previous poll. The transition to open
    /// triggers a round right away.
    was_open: bool,
    last_run: Option<Instant>,
}

#[derive(Default)]
pub(super) struct AutoSync(Mutex<Schedule>);

impl Backend {
    /// Periodic poll from the interface. Runs a synchronization when the
    /// vault has just opened, or the interval since the last one has passed —
    /// and an account is connected and no round is in progress.
    pub fn auto_sync_tick(&self) {
        let open = self
            .status()
            .map(|status| status.initialized && !status.locked)
            .unwrap_or(false);
        let Ok(mut schedule) = self.auto_sync.0.lock() else {
            return;
        };
        let just_opened = open && !schedule.was_open;
        schedule.was_open = open;
        if !open
            || !self.auto_sync_enabled()
            || self.sync_user().is_none()
            || super::sync::sync_running()
        {
            return;
        }

        let failed = self
            .sync_reporter()
            .state()
            .is_some_and(|state| state.status == "error");
        let wait = if failed {
            AUTO_SYNC_BACKOFF
        } else {
            AUTO_SYNC_INTERVAL
        };
        let due = schedule.last_run.is_none_or(|last| last.elapsed() >= wait);
        if !just_opened && !due {
            return;
        }

        schedule.last_run = Some(Instant::now());
        drop(schedule);
        self.journal().info("Automatic synchronization");
        self.sync_now();
    }
}

impl Backend {
    /// Automatic synchronization is on for the open vault. Locked or
    /// unreadable counts as on: it is the default.
    pub fn auto_sync_enabled(&self) -> bool {
        self.vault()
            .and_then(|vault| vault.auto_sync_enabled())
            .unwrap_or(true)
    }

    pub fn set_auto_sync(&self, enabled: bool) -> anyhow::Result<()> {
        self.vault()?.set_auto_sync(enabled)
    }

    /// Status line of the panel: running, last time it succeeded, or nothing.
    pub fn sync_status_line(&self) -> String {
        if super::sync::sync_running() {
            return "Syncing…".to_owned();
        }
        super::sync::last_sync_ok()
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(|at| {
                let local = at.with_timezone(&chrono::Local);
                format!("Last synced at {}", local.format("%H:%M"))
            })
            .unwrap_or_default()
    }
}
