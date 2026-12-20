//! The live strip of a session: CPU, memory, load, uptime, disk.
//!
//! Sampling is a side effect on the server (a small command, on a channel of
//! its own, every few seconds), so it is opt-in per connection and decided
//! ONCE, when the session opens: changing the setting reaches the next
//! session, not the one already running.
//!
//! One task per session, hung off the same signals the tunnels use: the
//! session itself (the task holds only a `Weak`, so it can never keep a
//! closed connection alive), the session map (a block that closed removed its
//! entry) and `VaultManager::lock_signal`. After a lock the session survives
//! but its monitor does not come back by itself: a lock is the person saying
//! "I am not here", and nothing should keep poking a server meanwhile.
//!
//! Nothing here writes to the journal. A server that cannot be sampled is the
//! ordinary case (BSD, a router, a restricted shell), not an event.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use super::sessions::{Redraw, SessionState, SharedSessions};
use super::Backend;
use crate::libs::cancel::CancelToken;
use crate::libs::ssh::monitor::{cpu_between, CpuTicks, Reading, Sampled};
use crate::libs::ssh::SshSession;

/// Points kept per sparkline, and published to the interface.
pub const HISTORY: usize = 24;
/// How often the open sessions are checked for one that needs a monitor.
const SCAN: Duration = Duration::from_secs(2);
/// Samples in a row that may fail before the monitor gives up and hides.
const MAX_MISSES: u32 = 3;

/// What the strip shows for one session. `None` is a figure that could not
/// be read, and the interface shows it as nothing, never as zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GaugeView {
    pub session: String,
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
    pub swap: Option<f32>,
    pub disk: Option<f32>,
    pub load: Option<f32>,
    pub uptime_seconds: Option<u64>,
    /// Always [`HISTORY`] long, oldest first; `-1.0` marks "no reading yet".
    pub cpu_history: Vec<f32>,
    pub memory_history: Vec<f32>,
}

#[derive(Default)]
struct Gauge {
    cpu: Option<f32>,
    memory: Option<f32>,
    swap: Option<f32>,
    disk: Option<f32>,
    load: Option<f32>,
    uptime_seconds: Option<u64>,
    cpu_history: VecDeque<f32>,
    memory_history: VecDeque<f32>,
}

impl Gauge {
    fn absorb(&mut self, reading: &Reading, cpu: Option<f32>) {
        self.cpu = cpu;
        self.memory = reading.memory_percent;
        self.swap = reading.swap_percent;
        self.disk = reading.disk_percent;
        self.load = reading.load;
        self.uptime_seconds = reading.uptime_seconds;
        push_bounded(&mut self.cpu_history, cpu);
        push_bounded(&mut self.memory_history, reading.memory_percent);
    }

    fn view(&self, session: &str) -> GaugeView {
        GaugeView {
            session: session.to_string(),
            cpu: self.cpu,
            memory: self.memory,
            swap: self.swap,
            disk: self.disk,
            load: self.load,
            uptime_seconds: self.uptime_seconds,
            cpu_history: padded(&self.cpu_history),
            memory_history: padded(&self.memory_history),
        }
    }
}

/// A figure that was not read adds no point: a gap would be a lie in either
/// direction, and a zero would be a worse one.
fn push_bounded(history: &mut VecDeque<f32>, value: Option<f32>) {
    let Some(value) = value else { return };
    if history.len() == HISTORY {
        history.pop_front();
    }
    history.push_back(value.clamp(0.0, 100.0));
}

/// Slint cannot build arrays in expressions, so the list is always the same
/// length: the oldest slots are `-1` until enough samples have come in.
fn padded(history: &VecDeque<f32>) -> Vec<f32> {
    let missing = HISTORY.saturating_sub(history.len());
    std::iter::repeat_n(-1.0, missing)
        .chain(history.iter().copied())
        .collect()
}

#[derive(Default)]
struct State {
    /// Sessions already decided about, whether or not they are monitored.
    decided: HashSet<String>,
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

    fn clear(&self, id: &str) {
        let had = self
            .state
            .lock()
            .is_ok_and(|mut state| state.gauges.remove(id).is_some());
        if had {
            self.changed.notify();
        }
    }

    /// Forgets sessions that are gone, so ids do not pile up.
    fn retain(&self, open: &HashSet<String>) {
        let removed = self.state.lock().is_ok_and(|mut state| {
            state.decided.retain(|id| open.contains(id));
            let before = state.gauges.len();
            state.gauges.retain(|id, _| open.contains(id));
            state.gauges.len() != before
        });
        if removed {
            self.changed.notify();
        }
    }

    /// Marks a session as decided; false when it already was.
    fn decide(&self, id: &str) -> bool {
        self.state
            .lock()
            .is_ok_and(|mut state| state.decided.insert(id.to_string()))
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

    /// Starts a monitor for each session that opens with the setting on.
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
                    if !monitors.decide(&id) || !options.monitor {
                        continue;
                    }
                    let task = Task {
                        id,
                        session,
                        interval: options.monitor_interval(),
                        lock,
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
    sessions: SharedSessions,
    monitors: Monitors,
}

impl Task {
    async fn run(self) {
        let mut previous: Option<CpuTicks> = None;
        let mut misses = 0;
        // Whether the figures still on screen are worth keeping at the end.
        let mut keep = false;
        loop {
            if self.lock.is_cancelled() || !self.still_open() {
                break;
            }
            let Some(session) = self.session.upgrade() else {
                break;
            };
            let sampled = session.sample(&self.lock).await;
            drop(session);
            match sampled {
                Sampled::Read(reading) => {
                    misses = 0;
                    let cpu = reading
                        .cpu
                        .zip(previous)
                        .and_then(|(now, before)| cpu_between(before, now));
                    previous = reading.cpu;
                    if !reading.is_empty() {
                        self.monitors.publish(&self.id, &reading, cpu);
                    }
                    // No `/proc` here, and there never will be: asking again
                    // would only cost the server. The disk, if `df` answered,
                    // stays as it was read.
                    if !reading.has_proc() {
                        keep = !reading.is_empty();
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
                () = tokio::time::sleep(self.interval) => {}
            }
        }
        if !keep {
            self.monitors.clear(&self.id);
        }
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
    fn the_history_is_always_the_same_length_and_never_grows() {
        let mut gauge = Gauge::default();
        assert_eq!(gauge.view("a").cpu_history.len(), HISTORY);
        assert!(gauge.view("a").cpu_history.iter().all(|point| *point < 0.0));
        for step in 0..100 {
            let reading = Reading::default();
            gauge.absorb(&reading, Some(step as f32 % 100.0));
        }
        let view = gauge.view("a");
        assert_eq!(view.cpu_history.len(), HISTORY);
        assert_eq!(gauge.cpu_history.len(), HISTORY);
        assert_eq!(view.cpu_history[HISTORY - 1], 99.0);
    }

    /// A reading without a figure adds no point: not a zero.
    #[test]
    fn a_missing_figure_leaves_no_point() {
        let mut gauge = Gauge::default();
        gauge.absorb(&Reading::default(), None);
        assert!(gauge.cpu_history.is_empty());
        assert_eq!(gauge.view("a").cpu, None);
    }

    #[test]
    fn a_figure_out_of_range_is_clamped_in_the_history() {
        let mut history = VecDeque::new();
        push_bounded(&mut history, Some(250.0));
        push_bounded(&mut history, Some(-4.0));
        assert_eq!(history, VecDeque::from([100.0, 0.0]));
    }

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
        assert!(monitors.decide("a"));
        assert!(!monitors.decide("a"));
        monitors.retain(&HashSet::new());
        assert!(monitors.decide("a"));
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
