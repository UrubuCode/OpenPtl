//! Publishes the server strips (`SessionStore.gauges`) whenever one changes.
//!
//! Its own notice and not the terminal's: that one fires on every byte of
//! output, and a strip changes once every few seconds at most.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, DiskRow, GaugeRow, GraphItem, SessionStore};
use crate::backend::{Backend, GaugeView};
use crate::lang;

pub fn bind(window: &AppWindow, backend: &Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(backend);
    backend.on_gauges_changed(move || {
        let facade = Arc::clone(&facade);
        let _ = handle.upgrade_in_event_loop(move |window| {
            let rows: Vec<GaugeRow> = facade.gauges().iter().map(to_gauge_row).collect();
            window
                .global::<SessionStore>()
                .set_gauges(ModelRc::new(VecModel::from(rows)));
        });
    });
}

/// The history as an SVG path, in a 100x100 box with y measured downwards.
///
/// Built here and not in Slint: a path is a string, and assembling one from a
/// list inside Slint expressions is far worse than doing it where the numbers
/// already live.
///
/// A slot never read counts as **zero**, not as a gap. The owner asked for a
/// line that starts at the floor and rises with use: leaving the unread slots
/// out drew a line that began partway across, which reads as missing data
/// rather than as a quiet server.
fn spark_path(points: &[f32]) -> slint::SharedString {
    if points.is_empty() {
        return slint::SharedString::new();
    }
    let last = points.len().saturating_sub(1).max(1) as f32;
    let mut path = String::with_capacity(points.len() * 12);
    for (index, point) in points.iter().enumerate() {
        let x = index as f32 / last * 100.0;
        let y = 100.0 - point.clamp(0.0, 100.0);
        let step = if index == 0 { 'M' } else { 'L' };
        path.push_str(&format!("{step}{x:.1} {y:.1} "));
    }
    path.trim_end().into()
}

/// `-1` and an empty text are how the interface spells "not read".
fn to_gauge_row(view: &GaugeView) -> GaugeRow {
    let percent = |value: Option<f32>| value.unwrap_or(-1.0);
    let disks: Vec<DiskRow> = view
        .disks
        .iter()
        .map(|disk| DiskRow {
            mount: disk.mount.as_str().into(),
            percent: disk.percent,
            history: spark_path(&disk.history),
        })
        .collect();
    let mut graphs: Vec<GraphItem> = Vec::with_capacity(2 + disks.len());
    if let Some(cpu) = view.cpu {
        graphs.push(GraphItem {
            kind: 0,
            name: "CPU".into(),
            history: spark_path(&view.cpu_history),
            value: cpu,
        });
    }
    if let Some(memory) = view.memory {
        graphs.push(GraphItem {
            kind: 1,
            name: lang::tr("Memory").into(),
            history: spark_path(&view.memory_history),
            value: memory,
        });
    }
    for disk in &view.disks {
        graphs.push(GraphItem {
            kind: 2,
            name: if disk.mount == "/" {
                lang::tr("root").into()
            } else {
                disk.mount.as_str().into()
            },
            history: spark_path(&disk.history),
            value: disk.percent,
        });
    }

    GaugeRow {
        graphs: ModelRc::new(VecModel::from(graphs)),
        session: view.session.as_str().into(),
        cpu: percent(view.cpu),
        memory: percent(view.memory),
        swap: percent(view.swap),
        disk: percent(view.disk),
        load: view
            .load
            .map(|load| format!("{load:.2}"))
            .unwrap_or_default()
            .into(),
        uptime: view
            .uptime_seconds
            .map(crate::backend::format_uptime)
            .unwrap_or_default()
            .into(),
        cpu_history: spark_path(&view.cpu_history),
        memory_history: spark_path(&view.memory_history),
        disks: ModelRc::new(VecModel::from(disks)),
    }
}
