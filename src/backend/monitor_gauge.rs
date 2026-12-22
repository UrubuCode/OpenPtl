//! What the session strip keeps per session: the latest figures and the short
//! history behind each sparkline. Memory only; nothing here is persisted or
//! journalled.

use std::collections::VecDeque;

use crate::libs::ssh::monitor::Reading;
use crate::libs::ssh::monitor_disks::Disk;

/// Points kept per sparkline, and published to the interface. At the default
/// five seconds that is two minutes of CPU; for a disk, asked once a minute,
/// it is about twenty-four. A figure costs 96 bytes of history, so a session
/// with CPU, memory and six disks holds under a kilobyte.
pub const HISTORY: usize = 24;

/// One disk of the strip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskView {
    pub mount: String,
    pub percent: f32,
    /// Always [`HISTORY`] long, oldest first; `-1.0` marks "no reading yet".
    pub history: Vec<f32>,
}

/// What the strip shows for one session. `None` is a figure that could not
/// be read, and the interface shows it as nothing, never as zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GaugeView {
    pub session: String,
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
    pub swap: Option<f32>,
    /// The root's, or the first disk's when there is no root.
    pub disk: Option<f32>,
    pub load: Option<f32>,
    pub uptime_seconds: Option<u64>,
    /// Always [`HISTORY`] long, oldest first; `-1.0` marks "no reading yet".
    pub cpu_history: Vec<f32>,
    pub memory_history: Vec<f32>,
    pub disks: Vec<DiskView>,
}

#[derive(Default)]
struct DiskGauge {
    mount: String,
    percent: f32,
    history: VecDeque<f32>,
}

#[derive(Default)]
pub(super) struct Gauge {
    cpu: Option<f32>,
    memory: Option<f32>,
    swap: Option<f32>,
    load: Option<f32>,
    uptime_seconds: Option<u64>,
    cpu_history: VecDeque<f32>,
    memory_history: VecDeque<f32>,
    disks: Vec<DiskGauge>,
}

impl Gauge {
    pub(super) fn absorb(&mut self, reading: &Reading, cpu: Option<f32>) {
        self.cpu = cpu;
        self.memory = reading.memory_percent;
        self.swap = reading.swap_percent;
        self.load = reading.load;
        self.uptime_seconds = reading.uptime_seconds;
        push_bounded(&mut self.cpu_history, cpu);
        push_bounded(&mut self.memory_history, reading.memory_percent);
    }

    /// A disk that is still there keeps its history; one that is gone loses it.
    pub(super) fn absorb_disks(&mut self, disks: &[Disk]) {
        let mut before = std::mem::take(&mut self.disks);
        self.disks = disks
            .iter()
            .map(|disk| {
                let mut gauge = before
                    .iter_mut()
                    .find(|known| known.mount == disk.mount)
                    .map(std::mem::take)
                    .unwrap_or_else(|| DiskGauge {
                        mount: disk.mount.clone(),
                        ..DiskGauge::default()
                    });
                gauge.percent = disk.percent;
                push_bounded(&mut gauge.history, Some(disk.percent));
                gauge
            })
            .collect();
    }

    pub(super) fn view(&self, session: &str) -> GaugeView {
        let root = self.disks.iter().find(|disk| disk.mount == "/");
        GaugeView {
            session: session.to_string(),
            cpu: self.cpu,
            memory: self.memory,
            swap: self.swap,
            disk: root.or(self.disks.first()).map(|disk| disk.percent),
            load: self.load,
            uptime_seconds: self.uptime_seconds,
            cpu_history: padded(&self.cpu_history),
            memory_history: padded(&self.memory_history),
            disks: self
                .disks
                .iter()
                .map(|disk| DiskView {
                    mount: disk.mount.clone(),
                    percent: disk.percent,
                    history: padded(&disk.history),
                })
                .collect(),
        }
    }
}

/// A figure that was not read adds no point: a gap would be a lie in either
/// direction, and a zero would be a worse one.
pub(super) fn push_bounded(history: &mut VecDeque<f32>, value: Option<f32>) {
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
    fn a_disk_keeps_its_history_and_a_vanished_one_loses_it() {
        let disk = |mount: &str, percent| Disk {
            mount: mount.into(),
            percent,
        };
        let mut gauge = Gauge::default();
        gauge.absorb_disks(&[disk("/", 40.0), disk("/data", 10.0)]);
        gauge.absorb_disks(&[disk("/", 41.0), disk("/data", 10.0)]);
        let view = gauge.view("a");
        assert_eq!(view.disk, Some(41.0));
        assert_eq!(view.disks[0].history[HISTORY - 2..], [40.0, 41.0]);
        assert_eq!(view.disks[0].history.len(), HISTORY);
        gauge.absorb_disks(&[disk("/", 41.0)]);
        assert_eq!(gauge.view("a").disks.len(), 1);
        gauge.absorb_disks(&[disk("/", 41.0), disk("/data", 12.0)]);
        // Came back: a new history, not the old one.
        assert_eq!(gauge.view("a").disks[1].history[HISTORY - 2], -1.0);
    }
}
