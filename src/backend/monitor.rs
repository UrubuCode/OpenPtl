//! The live strip of a session: CPU, memory, load, uptime and disks.
//!
//! Sampling is a side effect on the server (a small command, on a channel of
//! its own, every few seconds), so it is opt-in per connection. The setting is
//! looked at again every [`RECHECK`] for each open session, so turning it on or
//! off reaches a session that is already open, within a few seconds.
//!
//! One task per session, hung off the same signals the tunnels use: the
//! session itself (the task holds only a `Weak`, so it can never keep a
//! closed connection alive), the session map (a block that closed removed its
//! entry) and `VaultManager::lock_signal`. After a lock the session survives
//! but its monitor does not come back by itself: a lock is the person saying
//! "I am not here", and nothing should keep poking a server meanwhile.
//!
//! The history behind each sparkline lives here and nowhere else: [`HISTORY`]
//! points per figure, in memory, gone with the session. Nothing here writes to
//! the journal. A server that cannot be sampled is the ordinary case (BSD, a
//! router, a restricted shell), not an event.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use super::monitor_gauge::Gauge;
pub use super::monitor_gauge::GaugeView;
use super::sessions::{Redraw, SessionState, SharedSessions};
use super::Backend;
use crate::libs::cancel::CancelToken;
use crate::libs::ssh::monitor::{cpu_between, CpuTicks, Reading, Sampled};
use crate::libs::ssh::monitor_disks::Disk;
use crate::libs::ssh::SshSession;

/// How often the open sessions are visited.
const SCAN: Duration = Duration::from_secs(2);
/// How often a session's setting is read again. Reading it opens and decrypts
/// a vault file, which is not worth doing every scan for a setting that
/// changes by hand.
const RECHECK: Duration = Duration::from_secs(300);
/// How often the disks are asked for. They fill in minutes, not seconds.
const DISK_EVERY: Duration = Duration::from_secs(60);
/// Samples in a row that may fail before the monitor gives up and hides.
const MAX_MISSES: u32 = 3;

#[derive(Default)]
struct State {
    /// Sessions whose monitor was started while the setting is on. It stays
    /// there after the task ends by itself (no `/proc`, a lock), so the next
    /// visit does not start it again; turning the setting off forgets it.
    decided: HashSet<String>,
    /// When each session's setting was last read.
    checked: HashMap<String, Instant>,
    /// Stops the task of a session whose setting went off.
    running: HashMap<String, CancelToken>,
    gauges: HashMap<String, Gauge>,
}

/// The monitors of every open session.
#[derive(Default, Clone)]
pub struct Monitors {
    state: Arc<Mutex<State>>,
    changed: Redraw,
}

impl Monitors {
    fn publish(&self, id: &str, reading: &Reading, cpu: Option<f32>) {
        if let Ok(mut state) = self.state.lock() {
            state
                .gauges
                .entry(id.to_string())
                .or_default()
                .absorb(reading, cpu);
        }
        self.changed.notify();
    }

    fn publish_disks(&self, id: &str, disks: &[Disk]) {
        if let Ok(mut state) = self.state.lock() {
            state
                .gauges
                .entry(id.to_string())
                .or_default()
                .absorb_disks(disks);
        }
        self.changed.notify();
    }

    fn has(&self, id: &str) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.gauges.contains_key(id))
    }

    fn clear(&self, id: &str) {
        let had = self.state.lock().is_ok_and(|mut state| {
            state.running.remove(id);
            state.gauges.remove(id).is_some()
        });
        if had {
            self.changed.notify();
        }
    }

    /// Forgets sessions that are gone, so ids do not pile up.
    fn retain(&self, open: &HashSet<String>) {
        let removed = self.state.lock().is_ok_and(|mut state| {
            state.decided.retain(|id| open.contains(id));
            state.checked.retain(|id, _| open.contains(id));
            state.running.retain(|id, _| open.contains(id));
            let before = state.gauges.len();
            state.gauges.retain(|id, _| open.contains(id));
            state.gauges.len() != before
        });
        if removed {
            self.changed.notify();
        }
    }

    /// Whether this session's setting is due to be read again.
    ///
    /// Reading it means reading a vault file, so it happens when a session is
    /// new or when somebody saved the connection -- not on a clock. Polling
    /// every few seconds cost a decrypt per open session forever, including
    /// the sessions with the monitor OFF, which is the default: a feature
    /// nobody turned on must not cost anything.
    ///
    /// `RECHECK` stays as a slow backstop, in case a save happens somewhere
    /// that forgets to call [`Monitors::recheck`].
    fn due(&self, id: &str) -> bool {
        self.state.lock().is_ok_and(|mut state| {
            let due = state
                .checked
                .get(id)
                .is_none_or(|at| at.elapsed() >= RECHECK);
            if due {
                state.checked.insert(id.to_string(), Instant::now());
            }
            due
        })
    }

    /// Forgets when each session was last checked, so the next scan reads the
    /// setting again. Called when a connection is saved.
    pub(super) fn recheck(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.checked.clear();
        }
    }

    /// Marks a session as decided and remembers how to stop it; false when it
    /// already was.
    fn decide(&self, id: &str, stop: &CancelToken) -> bool {
        self.state.lock().is_ok_and(|mut state| {
            let fresh = state.decided.insert(id.to_string());
            if fresh {
                state.running.insert(id.to_string(), stop.clone());
            }
            fresh
        })
    }

    /// The setting is off: ends the task, if any, and takes the strip away.
    fn switch_off(&self, id: &str) {
        let had = self.state.lock().is_ok_and(|mut state| {
            state.decided.remove(id);
            if let Some(stop) = state.running.remove(id) {
                stop.cancel();
            }
            state.gauges.remove(id).is_some()
        });
        if had {
            self.changed.notify();
        }
    }

    fn views(&self) -> Vec<GaugeView> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        let mut views: Vec<_> = state
            .gauges
            .iter()
            .map(|(id, gauge)| gauge.view(id))
            .collect();
        views.sort_by(|a, b| a.session.cmp(&b.session));
        views
    }
}

impl Backend {
    /// The strips to show, one per monitored session.
    pub fn gauges(&self) -> Vec<GaugeView> {
        self.monitors.views()
    }

    /// Sets who is told when a strip changes. Separate from the terminal's
    /// notice, which fires on every byte of output.
    pub fn on_gauges_changed(&self, callback: impl Fn() + Send + Sync + 'static) {
        self.monitors.changed.set(callback);
    }

    /// Starts a monitor for each session whose setting is on, and ends the
    /// ones whose setting went off.
    pub(super) fn watch_sessions_for_monitor(&self) {
        let vault = Arc::clone(&self.vault);
        let sessions = Arc::clone(&self.sessions);
        let monitors = self.monitors.clone();
        let handle = self.runtime.handle().clone();
        self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(SCAN).await;
                let open = open_sessions(&sessions);
                monitors.retain(&open.iter().map(|(id, _, _)| id.clone()).collect());
                for (id, profile_id, session) in open {
                    if !monitors.due(&id) {
                        continue;
                    }
                    // A locked vault cannot say what the setting is: look
                    // again next time rather than deciding "off".
                    let Some((options, lock)) = vault.lock().ok().and_then(|vault| {
                        Some((
                            vault.connection_options(&profile_id).ok()?,
                            vault.lock_signal().ok()?,
                        ))
                    }) else {
                        continue;
                    };
                    if !options.monitor {
                        monitors.switch_off(&id);
                        continue;
                    }
                    let stop = CancelToken::new();
                    if !monitors.decide(&id, &stop) {
                        continue;
                    }
                    let task = Task {
                        id,
                        session,
                        interval: options.monitor_interval(),
                        lock,
                        stop,
                        sessions: Arc::clone(&sessions),
                        monitors: monitors.clone(),
                    };
                    handle.spawn(task.run());
                }
            }
        });
    }
}

/// Sessions with a shell, as (id, connection id, handle).
fn open_sessions(sessions: &SharedSessions) -> Vec<(String, String, Weak<SshSession>)> {
    let Ok(sessions) = sessions.lock() else {
        return Vec::new();
    };
    sessions
        .iter()
        .filter_map(|(id, open)| match &open.state {
            SessionState::Open(live) => Some((
                id.clone(),
                open.profile_id.clone(),
                Arc::downgrade(&live.session),
            )),
            _ => None,
        })
        .collect()
}

struct Task {
    id: String,
    /// Weak: the monitor must never be what keeps a closed session alive.
    session: Weak<SshSession>,
    interval: Duration,
    lock: CancelToken,
    /// Cancelled when the setting goes off.
    stop: CancelToken,
    sessions: SharedSessions,
    monitors: Monitors,
}

impl Task {
    async fn run(self) {
        let mut previous: Option<CpuTicks> = None;
        let mut misses = 0;
        let mut disks_at: Option<Instant> = None;
        // Whether the figures still on screen are worth keeping at the end.
        let mut keep = false;
        loop {
            if self.ended() || !self.still_open() {
                break;
            }
            let Some(session) = self.session.upgrade() else {
                break;
            };
            let sampled = session.sample(&self.lock).await;
            // Disks ride along only when due, and a failure here is not a
            // missed sample: a `df` that hangs must not take the CPU with it.
            if matches!(sampled, Sampled::Read(_))
                && disks_at.is_none_or(|at| at.elapsed() >= DISK_EVERY)
            {
                disks_at = Some(Instant::now());
                if let Some(disks) = session.sample_disks(&self.lock).await {
                    if !self.ended() {
                        self.monitors.publish_disks(&self.id, &disks);
                    }
                }
            }
            drop(session);
            match sampled {
                Sampled::Read(reading) => {
                    misses = 0;
                    let cpu = reading
                        .cpu
                        .zip(previous)
                        .and_then(|(now, before)| cpu_between(before, now));
                    previous = reading.cpu;
                    if !reading.is_empty() && !self.ended() {
                        self.monitors.publish(&self.id, &reading, cpu);
                    }
                    // No `/proc` here, and there never will be: asking again
                    // would only cost the server. The disks, if `df` answered,
                    // stay as they were read.
                    if !reading.has_proc() {
                        keep = self.monitors.has(&self.id);
                        break;
                    }
                }
                Sampled::Missed => {
                    misses += 1;
                    if misses >= MAX_MISSES {
                        break;
                    }
                }
            }
            tokio::select! {
                () = self.lock.cancelled() => break,
                () = self.stop.cancelled() => break,
                () = tokio::time::sleep(self.interval) => {}
            }
        }
        if !keep && !self.stop.is_cancelled() {
            self.monitors.clear(&self.id);
        }
    }

    fn ended(&self) -> bool {
        self.lock.is_cancelled() || self.stop.is_cancelled()
    }

    fn still_open(&self) -> bool {
        self.sessions
            .lock()
            .is_ok_and(|sessions| sessions.get(&self.id).is_some())
    }
}

/// `3d 4h`, `5h 07m`, `12m`, `40s`: two units at most, so it stays narrow.
pub fn format_uptime(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m:02}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uptime_uses_two_units_at_most() {
        assert_eq!(format_uptime(40), "40s");
        assert_eq!(format_uptime(12 * 60), "12m");
        assert_eq!(format_uptime(5 * 3600 + 7 * 60), "5h 07m");
        assert_eq!(format_uptime(3 * 86_400 + 4 * 3600 + 59), "3d 4h");
    }

    #[test]
    fn a_session_is_decided_about_only_once() {
        let monitors = Monitors::default();
        let stop = CancelToken::new();
        assert!(monitors.decide("a", &stop));
        assert!(!monitors.decide("a", &stop));
        monitors.retain(&HashSet::new());
        assert!(monitors.decide("a", &stop));
    }

    /// Off and on again while the session stays open: the first task is
    /// stopped, its strip goes, and a second one may start.
    #[test]
    fn turning_it_off_stops_the_task_and_allows_a_new_one() {
        let monitors = Monitors::default();
        let first = CancelToken::new();
        assert!(monitors.decide("a", &first));
        monitors.publish("a", &Reading::default(), Some(10.0));
        monitors.switch_off("a");
        assert!(first.is_cancelled());
        assert!(monitors.views().is_empty());
        let second = CancelToken::new();
        assert!(monitors.decide("a", &second));
        assert!(!second.is_cancelled());
        // Off for a session that never had one is a no-op.
        monitors.switch_off("never");
    }

    #[test]
    fn the_setting_is_read_again_only_when_due() {
        let monitors = Monitors::default();
        assert!(monitors.due("a"));
        assert!(!monitors.due("a"));
    }

    #[test]
    fn gone_sessions_lose_their_figures() {
        let monitors = Monitors::default();
        monitors.publish("a", &Reading::default(), Some(10.0));
        assert_eq!(monitors.views().len(), 1);
        monitors.retain(&HashSet::new());
        assert!(monitors.views().is_empty());
    }
}
