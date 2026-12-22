//! Publishes the server strips (`SessionStore.gauges`) whenever one changes.
//!
//! Its own notice and not the terminal's: that one fires on every byte of
//! output, and a strip changes once every few seconds at most.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, DiskRow, GaugeRow, SessionStore};
use crate::backend::{Backend, GaugeView};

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

fn history(points: &[f32]) -> ModelRc<f32> {
    ModelRc::new(VecModel::from(points.to_vec()))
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
            history: history(&disk.history),
        })
        .collect();
    GaugeRow {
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
        cpu_history: history(&view.cpu_history),
        memory_history: history(&view.memory_history),
        disks: ModelRc::new(VecModel::from(disks)),
    }
}
