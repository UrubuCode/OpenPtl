//! Locking on inactivity.
//!
//! The window reports activity through `ShellStore.activity`; a timer asks
//! the facade and, if the deadline has passed, applies the locked vault to the
//! screen.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::{AppWindow, ShellStore};
use crate::backend::Backend;

/// Slack between checks. The minimum deadline is one minute, so 15 s of delay
/// in the worst case changes nothing for the user.
const CHECK_INTERVAL: Duration = Duration::from_secs(15);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let touching = Arc::clone(&backend);
    window
        .global::<ShellStore>()
        .on_activity(move || touching.touch_activity());

    let timer = Timer::default();
    let handle = window.as_weak();
    timer.start(TimerMode::Repeated, CHECK_INTERVAL, move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        if let Some(status) = backend.lock_if_idle() {
            super::bridge::apply_vault_status(&window, status);
        }
        // The same 15 s clock serves automatic synchronization: the decision to
        // run or not stays with the facade.
        backend.auto_sync_tick();
    });
    timer
}
