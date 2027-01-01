//! The question a device asks once: where its vault comes from.
//!
//! Shown on the first run only, before the password form, because with no vault
//! anywhere that form already decides the answer. The screen is
//! `ui/pages/vault-start.slint`, the same on a computer and on a phone.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zeroize::Zeroizing;

use super::bridge::{adopt_vault, report};
use super::{AppWindow, VaultStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::models::{SyncDestination, SyncTarget, VaultEntry};

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    // Where a vault comes from, on a device that has none.
    //
    // `starting` is decided ONCE, here. Recomputing it on every refresh would
    // put the chooser back over the name being typed, because the vault only
    // exists once the name is given.
    let first_run = backend
        .vaults()
        .map(|list| is_first_run(&list))
        .unwrap_or(false);
    window.global::<VaultStore>().set_starting(first_run);

    let handle = window.as_weak();
    window.global::<VaultStore>().on_start_local(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<VaultStore>();
        store.set_remote_error(SharedString::new());
        // The default vault is already there, waiting for a password: the form
        // under the chooser asks for it. Asking for a NAME here made a second
        // vault and left that one behind, empty, in the list for good.
        store.set_starting(false);
    });

    let handle = window.as_weak();
    let listing = Arc::clone(&backend);
    window
        .global::<VaultStore>()
        .on_start_remote(move |destination| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<VaultStore>();
            store.set_remote_error(SharedString::new());
            store.set_remote_ids(ModelRc::new(VecModel::<SharedString>::default()));
            store.set_remote_busy(true);

            let target = remote_target(destination);
            let handle = window.as_weak();
            let listing = Arc::clone(&listing);
            // Reading the destination is a network call: it goes off the
            // interface, or the window stops drawing while it waits.
            std::thread::spawn(move || {
                let outcome = listing.remote_vaults_at(target);
                let _ = handle.upgrade_in_event_loop(move |window| {
                    let store = window.global::<VaultStore>();
                    store.set_remote_busy(false);
                    match outcome {
                        Ok(ids) => {
                            let rows: Vec<SharedString> =
                                ids.iter().map(|id| id.as_str().into()).collect();
                            store.set_remote_ids(ModelRc::new(VecModel::from(rows)));
                        }
                        // GitHub answers here while the application is not
                        // registered with it: the reason IS the answer.
                        Err(error) => store.set_remote_error(report(&error)),
                    }
                });
            });
        });

    let handle = window.as_weak();
    let joining = Arc::clone(&backend);
    window
        .global::<VaultStore>()
        .on_remote_joined(move |destination, id, password| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<VaultStore>();
            store.set_remote_error(SharedString::new());
            store.set_remote_busy(true);

            let target = remote_target(destination);
            let id = id.to_string();
            let password = Zeroizing::new(password.to_string());
            let handle = window.as_weak();
            let joining = Arc::clone(&joining);
            std::thread::spawn(move || {
                let unused = joining
                    .vaults()
                    .ok()
                    .filter(|vaults| is_first_run(vaults))
                    .map(|vaults| vaults[0].id.clone());
                // The label is what the switcher shows: the id is a UUID and
                // reads as nothing. Renaming it is one click, in "Customize
                // vault".
                let label = lang::tr("Cloud vault");
                let outcome = joining
                    .vault_join_remote_at(target, &id, &label, &password)
                    .and_then(|status| match unused {
                        // The one the application made to have something to
                        // open. It never had a password, so it holds nothing.
                        Some(unused) => joining.vault_delete(&unused),
                        None => Ok(status),
                    });
                let _ = handle.upgrade_in_event_loop(move |window| {
                    window.global::<VaultStore>().set_remote_busy(false);
                    match outcome {
                        Ok(status) => {
                            let store = window.global::<VaultStore>();
                            store.set_starting(false);
                            // The content arrives later, through the log. What
                            // exists now is a local vault aligned with it, and
                            // it still has to be opened.
                            store.set_unlocking(true);
                            adopt_vault(&window, &joining, Ok(status));
                        }
                        Err(error) => window
                            .global::<VaultStore>()
                            .set_remote_error(report(&error)),
                    }
                });
            });
        });
}

/// Whether this device has never had a vault opened on it.
///
/// NOT "the index is empty": `Backend::new` creates the default vault when it
/// is, so by the time any of this runs there is always one and the question
/// would never be asked. A fresh install is that single vault with no password
/// yet — which is also the only state where the answer changes anything,
/// because a vault somebody has already opened cannot be replaced by one from
/// the cloud.
fn is_first_run(vaults: &[VaultEntry]) -> bool {
    vaults.len() == 1 && !vaults[0].initialized
}

/// The destination the opening screen asked for.
///
/// An int crosses rather than a name because it is a choice of the screen and
/// not something anybody types; anything unknown falls back to Drive, which is
/// also what a vault with no `sync_target.bin` uses.
fn remote_target(destination: i32) -> SyncTarget {
    SyncTarget {
        destination: if destination == 1 {
            SyncDestination::GitHub
        } else {
            SyncDestination::Drive
        },
        repository: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(initialized: bool) -> VaultEntry {
        VaultEntry {
            id: "a".into(),
            label: "Vault".into(),
            created_at: 0,
            initialized,
        }
    }

    #[test]
    fn a_fresh_install_is_one_vault_with_no_password() {
        assert!(is_first_run(&[entry(false)]));
    }

    /// The check used to be "the index is empty", which `Backend::new` makes
    /// impossible: it creates the default vault first, so the opening question
    /// was never asked on the one device that needed it.
    #[test]
    fn an_empty_index_never_happens_and_is_not_a_first_run() {
        assert!(!is_first_run(&[]));
    }

    #[test]
    fn a_vault_that_was_opened_is_not_a_first_run() {
        assert!(!is_first_run(&[entry(true)]));
    }

    /// Somebody with a second vault already answered this question once.
    #[test]
    fn more_than_one_vault_is_not_a_first_run() {
        assert!(!is_first_run(&[entry(false), entry(false)]));
    }
}
