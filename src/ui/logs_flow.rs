//! The logs page.
//!
//! The journal lives in the domain; here we only turn it into rows and react
//! to the request to clear it.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use super::{AppWindow, LogRow, LogStore};
use crate::backend::Backend;
use crate::libs::journal::Entry;

/// Reading cadence. The journal changes by user action, not continuously.
const REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let handle = window.as_weak();
    let clearing = Arc::clone(&backend);
    window.global::<LogStore>().on_cleared(move || {
        clearing.journal().clear();
        if let Some(window) = handle.upgrade() {
            refresh(&window, &clearing);
        }
    });

    let timer = Timer::default();
    let handle = window.as_weak();
    timer.start(TimerMode::Repeated, REFRESH_INTERVAL, move || {
        if let Some(window) = handle.upgrade() {
            refresh(&window, &backend);
        }
    });
    timer
}

fn refresh(window: &AppWindow, backend: &Backend) {
    let rows = backend
        .journal()
        .snapshot()
        .iter()
        .map(to_row)
        .collect::<Vec<_>>();
    window
        .global::<LogStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}

fn to_row(entry: &Entry) -> LogRow {
    LogRow {
        time: entry.time.as_str().into(),
        level: entry.level.label().into(),
        message: entry.message.as_str().into(),
    }
}
