//! Browser extension: confirm pairing, list and revoke.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::{AppWindow, BrowserRow, BrowserStore, VaultStore};
use crate::backend::Backend;
use crate::libs::vault::BrowserPairing;

/// Requests arrive on another thread; here we only check whether there are any.
const CHECK_INTERVAL: Duration = Duration::from_millis(400);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let store = window.global::<BrowserStore>();

    let handle = window.as_weak();
    let confirming = Arc::clone(&backend);
    store.on_pairing_confirmed(move |code| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let outcome = confirming.browser_pairing_confirm(&code);
        refresh(&window, &confirming);
        let message = outcome.err().map(|error| error.to_string());
        window
            .global::<BrowserStore>()
            .set_error(message.unwrap_or_default().into());
    });

    let answering = Arc::clone(&backend);
    store.on_asked_answered(move |allow| answering.browser_answer(allow));

    let handle = window.as_weak();
    let verifying = Arc::clone(&backend);
    store.on_presence_confirmed(move |password| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        window.global::<BrowserStore>().set_presence_busy(true);
        let handle = window.as_weak();
        verifying.browser_presence_verify(password.as_str().into(), move || {
            let _ = handle.upgrade_in_event_loop(|window| {
                window.global::<BrowserStore>().set_presence_busy(false);
            });
        });
    });
    let declining = Arc::clone(&backend);
    store.on_presence_refused(move || declining.browser_presence_refuse());

    let refusing = Arc::clone(&backend);
    store.on_pairing_refused(move || refusing.browser_pairing_refuse());

    let handle = window.as_weak();
    let revoking = Arc::clone(&backend);
    store.on_revoked(move |index| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let revoked = revoking.browser_pairings().and_then(|pairings| {
            let chosen = usize::try_from(index).ok().and_then(|i| pairings.get(i));
            chosen.map_or(Ok(()), |pairing| revoking.browser_unpair(&pairing.key))
        });
        refresh(&window, &revoking);
        if let Err(error) = revoked {
            let store = window.global::<BrowserStore>();
            store.set_error(format!("{error}").into());
        }
    });

    let timer = Timer::default();
    let handle = window.as_weak();
    let mut seen = backend.browser_revision();
    timer.start(TimerMode::Repeated, CHECK_INTERVAL, move || {
        if let Some(window) = handle.upgrade() {
            check(&window, &backend);
            let revision = backend.browser_revision();
            if revision != seen {
                seen = revision;
                super::site_logins_flow::refresh(&window, &backend);
            }
        }
    });
    timer
}

fn check(window: &AppWindow, backend: &Backend) {
    let store = window.global::<BrowserStore>();
    let pending: SharedString = backend.browser_pairing_pending().unwrap_or_default().into();
    if store.get_pending() != pending {
        store.set_error(SharedString::new());
        store.set_pending(pending);
    }

    let asked: SharedString = backend.browser_asked().unwrap_or_default().into();
    if store.get_asked() != asked {
        store.set_asked(asked);
    }

    let (presence, problem) = backend.browser_presence().unwrap_or_default();
    if store.get_presence() != presence.as_str() {
        store.set_presence(presence.into());
    }
    if store.get_presence_error() != problem.as_str() {
        store.set_presence_error(problem.into());
    }

    // The extension unlocked or locked the vault from outside the window: follow along.
    let shown = window.global::<VaultStore>().get_state();
    let Some(open) = backend.is_open_now() else {
        return;
    };
    if !shown.initialized || shown.locked != open {
        return;
    }
    if let Ok(status) = backend.status() {
        if open {
            super::bridge::after_unlock(window, backend, status);
        } else {
            super::bridge::apply_vault_status(window, status);
        }
    }
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    let rows: Vec<BrowserRow> = backend
        .browser_pairings()
        .unwrap_or_default()
        .iter()
        .map(to_row)
        .collect();
    let store = window.global::<BrowserStore>();
    store.set_rows(ModelRc::new(VecModel::from(rows)));
}

fn to_row(pairing: &BrowserPairing) -> BrowserRow {
    let since = chrono::DateTime::from_timestamp(pairing.created_at, 0)
        .map(|at| at.with_timezone(&chrono::Local).format("%d/%m/%Y"))
        .map(|date| date.to_string())
        .unwrap_or_default();
    BrowserRow {
        browser: pairing.browser.as_str().into(),
        since: since.into(),
    }
}
