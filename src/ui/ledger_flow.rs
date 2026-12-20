//! Unlocking the vault with a Ledger: the opening screen and Settings.
//!
//! The device waits for the owner to confirm for up to two minutes, so nothing
//! here runs in the callback: the facade works outside the event loop and the
//! result comes back through `upgrade_in_event_loop`.

use std::sync::Arc;

use slint::{ComponentHandle, SharedString};

use super::{bridge, AppWindow, LedgerStore, VaultStore};
use crate::backend::Backend;
use crate::lang;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    refresh(window, &backend);
    bind_unlock(window, Arc::clone(&backend));
    bind_enable(window, Arc::clone(&backend));
    bind_disable(window, backend);
}

/// Reads again whether the selected vault opens with the Ledger. Called every
/// time the selected vault changes and after enabling or disabling.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    let availability = backend.ledger_availability();
    let store = window.global::<LedgerStore>();
    store.set_supported(availability.supported);
    store.set_enabled(availability.enabled);
    store.set_address(availability.address.into());
}

fn bind_unlock(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window.global::<LedgerStore>().on_unlock_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        if window.global::<LedgerStore>().get_waiting() {
            return;
        }
        window.global::<VaultStore>().set_error(SharedString::new());
        set_waiting(&window, true);

        let deliver = handle.clone();
        let opened = Arc::clone(&backend);
        backend.ledger_unlock(move |outcome| {
            let _ = deliver.upgrade_in_event_loop(move |window| {
                set_waiting(&window, false);
                match outcome {
                    Ok(status) => bridge::after_unlock(&window, &opened, status),
                    Err(error) => window
                        .global::<VaultStore>()
                        .set_error(format!("{error}").into()),
                }
            });
        });
    });
}

fn bind_enable(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<LedgerStore>()
        .on_enable_requested(move |password| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if window.global::<LedgerStore>().get_waiting() {
                return;
            }
            set_waiting(&window, true);
            window.global::<LedgerStore>().set_message(
                lang::tr("Confirm on the Ledger, twice: the second checks the first.").into(),
            );

            let deliver = handle.clone();
            let enabled = Arc::clone(&backend);
            backend.ledger_enable(password.to_string(), move |outcome| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    set_waiting(&window, false);
                    let message = match outcome {
                        Ok(_) => lang::tr("Ledger enabled. The master password still works."),
                        Err(error) => format!("{error}"),
                    };
                    window.global::<LedgerStore>().set_message(message.into());
                    refresh(&window, &enabled);
                });
            });
        });
}

fn bind_disable(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<LedgerStore>()
        .on_disable_requested(move || {
            let deliver = handle.clone();
            let disabled = Arc::clone(&backend);
            backend.ledger_disable(move |outcome| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    let message = match outcome {
                        Ok(()) => lang::tr(
                            "Ledger disabled. The vault opens only with the master password.",
                        ),
                        Err(error) => format!("{error}"),
                    };
                    window.global::<LedgerStore>().set_message(message.into());
                    refresh(&window, &disabled);
                });
            });
        });
}

/// Waiting for the device also disables the password form: opening through
/// both paths at the same time would only confuse the result.
fn set_waiting(window: &AppWindow, waiting: bool) {
    window.global::<LedgerStore>().set_waiting(waiting);
    window.global::<VaultStore>().set_busy(waiting);
}
