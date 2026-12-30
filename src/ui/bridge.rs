//! Bridge between the callbacks declared in `ui/main.slint` and the `backend` facade.
//!
//! The UI only emits intentions; every business rule lives in the domain modules.
//! Each callback is registered once in `run` and uses a weak handle to the window
//! to avoid the reference cycle that would leak the `AppWindow`.

use std::sync::Arc;

use anyhow::Result;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use zeroize::Zeroizing;

use super::mappers::draft_from_link;
use super::{
    applications_flow, applications_list, browser_flow, connections_flow, dev_unlock, groups_flow,
    inactivity_flow, keychain_flow, known_hosts_flow, ledger_flow, logs_flow, notes_flow,
    settings_flow, site_logins_flow, sync_flow, update_flow, window_flow, workspace_flow,
};
use super::{AppWindow, ShellStore, VaultRow, VaultState, VaultStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::deeplink;
use crate::libs::models::{SyncDestination, SyncTarget, VaultEntry, VaultStatus};

use crate::libs::vault::MIN_MASTER_PASSWORD as MIN_PASSWORD_LEN;

pub fn run() -> Result<()> {
    let backend = Arc::new(Backend::new()?);
    // Only now can a transport reach the route layer: the channels were
    // built inside `Backend::new`, before this `Arc` existed.
    backend.wire_api();
    let window = AppWindow::new()?;

    apply_vault_status(&window, backend.status()?);
    refresh_vaults(&window, &backend);
    apply_environment(&window, &backend);
    window_flow::bind(&window);
    window_flow::center(&window);
    workspace_flow::bind(&window, Arc::clone(&backend));
    bind_vault(&window, Arc::clone(&backend));
    super::vault_look_flow::bind(&window, Arc::clone(&backend));
    connections_flow::bind(&window, Arc::clone(&backend));
    super::connection_editor_flow::bind(&window, Arc::clone(&backend));
    groups_flow::bind(&window, Arc::clone(&backend));
    // The drain timer lives as long as the window does.
    keychain_flow::bind(&window, Arc::clone(&backend));
    known_hosts_flow::bind(&window, Arc::clone(&backend));
    let _logs_refresh = logs_flow::bind(&window, Arc::clone(&backend));
    super::session_flow::bind(&window, Arc::clone(&backend));
    super::connect_flow::bind(&window, Arc::clone(&backend));
    super::files_flow::bind(&window, Arc::clone(&backend));
    super::files_ops::bind(&window, Arc::clone(&backend));
    super::files_perms::bind(&window, Arc::clone(&backend));
    super::editor_flow::bind(&window, Arc::clone(&backend));
    // Deletes the plaintext copies of remote files when the window closes.
    let _external_copies = super::external_edit_flow::bind(&window, Arc::clone(&backend));
    settings_flow::bind(&window, Arc::clone(&backend));
    super::shortcuts_flow::bind(&window);
    notes_flow::bind(&window, Arc::clone(&backend));
    site_logins_flow::bind(&window, Arc::clone(&backend));
    super::termius_flow::bind(&window, Arc::clone(&backend));
    super::mobaxterm_flow::bind(&window, Arc::clone(&backend));
    super::browser_import_flow::bind(&window, Arc::clone(&backend));
    super::login_groups::bind(&window, Arc::clone(&backend));
    let _browser_check = browser_flow::bind(&window, Arc::clone(&backend));
    let _agent_check = applications_flow::bind(&window, Arc::clone(&backend));
    applications_list::bind(&window, Arc::clone(&backend));
    ledger_flow::bind(&window, Arc::clone(&backend));
    let _sync_refresh = sync_flow::bind(&window, Arc::clone(&backend));
    update_flow::bind(&window, Arc::clone(&backend));
    let _idle_check = inactivity_flow::bind(&window, Arc::clone(&backend));

    try_dev_unlock(&window);

    window.run()?;
    Ok(())
}

/// List of vaults and which one is selected.
pub fn refresh_vaults(window: &AppWindow, backend: &Backend) {
    let Ok(entries) = backend.vaults() else {
        return;
    };
    let (selected, label) = backend
        .selected_vault()
        .ok()
        .flatten()
        .map(|entry| (entry.id, entry.label))
        .unwrap_or_default();
    let looks = backend.vault_looks().unwrap_or_default();

    let rows: Vec<VaultRow> = entries
        .iter()
        .map(|entry| {
            let (look, path) = looks.get(&entry.id).cloned().unwrap_or_default();
            let picture = path.and_then(|path| Image::load_from_path(&path).ok());
            VaultRow {
                id: entry.id.as_str().into(),
                label: entry.label.as_str().into(),
                initialized: entry.initialized,
                colour: look.colour.into(),
                icon: look.icon.into(),
                has_picture: picture.is_some(),
                picture: picture.unwrap_or_default(),
            }
        })
        .collect();

    let current = rows.iter().find(|row| row.id == selected.as_str());
    let current = current.cloned().unwrap_or_default();
    let store = window.global::<VaultStore>();
    store.set_selected_colour(current.colour);
    store.set_selected_icon(current.icon);
    store.set_selected_has_picture(current.has_picture);
    store.set_selected_picture(current.picture);

    window
        .global::<VaultStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
    window
        .global::<VaultStore>()
        .set_selected(selected.as_str().into());
    window
        .global::<VaultStore>()
        .set_selected_label(label.as_str().into());
    // The Ledger is per vault: switching vaults changes whether the button appears.
    ledger_flow::refresh(window, backend);
}

/// Applies the vault switch: the screen goes back to the password form, now
/// pointing at the new vault. Nothing from the previous vault survives because
/// the facade locks before switching.
fn adopt_vault(window: &AppWindow, backend: &Backend, outcome: Result<VaultStatus, anyhow::Error>) {
    match outcome {
        Ok(status) => {
            window.global::<VaultStore>().set_error(SharedString::new());
            apply_vault_status(window, status);
            refresh_vaults(window, backend);
        }
        Err(error) => window.global::<VaultStore>().set_error(report(&error)),
    }
}

fn bind_vault(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let choosing = Arc::clone(&backend);
    window
        .global::<VaultStore>()
        .on_selected_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let outcome = choosing.vault_select(&id);
            adopt_vault(&window, &choosing, outcome);
        });

    let handle = window.as_weak();
    let naming = Arc::clone(&backend);
    window.global::<VaultStore>().on_new_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match naming.lock() {
            Ok(status) => {
                window.global::<VaultStore>().set_naming(true);
                apply_vault_status(&window, status);
            }
            Err(error) => window.global::<VaultStore>().set_error(report(&error)),
        }
    });

    let handle = window.as_weak();
    let creating = Arc::clone(&backend);
    window.global::<VaultStore>().on_created(move |label| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let outcome = creating.vault_create(&label);
        adopt_vault(&window, &creating, outcome);
    });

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
        store.set_starting(false);
        store.set_naming(true);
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
                // The label is what the switcher shows: the id is a UUID and
                // reads as nothing. Renaming it is one click, in "Customize
                // vault".
                let label = lang::tr("Cloud vault");
                let outcome = joining.vault_join_remote_at(target, &id, &label, &password);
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

    let handle = window.as_weak();
    window
        .global::<VaultStore>()
        .on_submitted(move |password, confirmation| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let initialized = window.global::<VaultStore>().get_state().initialized;

            if let Some(problem) = validate_password(&password, &confirmation, initialized) {
                refuse(&window, problem.into());
                return;
            }

            window.global::<VaultStore>().set_error(SharedString::new());
            window.global::<VaultStore>().set_busy(true);

            open_in_background(&window, Arc::clone(&backend), password, initialized);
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

/// Argon2id takes half a second: it runs off the interface so the window keeps
/// drawing the indicator.
fn open_in_background(
    window: &AppWindow,
    backend: Arc<Backend>,
    password: SharedString,
    initialized: bool,
) {
    let handle = window.as_weak();
    let password = Zeroizing::new(password.to_string());
    std::thread::spawn(move || {
        let outcome = if initialized {
            backend.unlock(&password)
        } else {
            backend.initialize(&password)
        };
        // With no window there is nothing to update.
        let _ = handle.upgrade_in_event_loop(move |window| {
            window.global::<VaultStore>().set_busy(false);
            match outcome {
                Ok(status) => after_unlock(&window, &backend, status),
                Err(error) => refuse(&window, report(&error)),
            }
        });
    });
}

/// Password refused: the message appears and the card shakes.
fn refuse(window: &AppWindow, message: SharedString) {
    let store = window.global::<VaultStore>();
    store.set_error(message);
    store.set_failures(store.get_failures().wrapping_add(1));
}

/// Everything the interface reloads when the vault opens, by password or by the
/// Ledger.
pub fn after_unlock(window: &AppWindow, backend: &Backend, status: VaultStatus) {
    apply_vault_status(window, status);
    // The next lock goes back to the vault choice.
    window.global::<VaultStore>().set_unlocking(false);
    refresh_vaults(window, backend);
    connections_flow::refresh(window, backend);
    keychain_flow::refresh(window, backend);
    known_hosts_flow::refresh(window, backend);
    settings_flow::refresh(window, backend);
    notes_flow::refresh(window, backend);
    site_logins_flow::refresh(window, backend);
    browser_flow::refresh(window, backend);
    applications_flow::refresh(window, backend);
    // The list itself, which lives in `apps.bin` and so can only be read
    // once there is a key. Without this line it stayed as `bind` left it
    // at startup -- empty, because the vault was locked then -- so a
    // bridge that had enrolled still showed as never connected, and the
    // row the editor opened was the stale one.
    applications_list::refresh(window, backend);
    sync_flow::refresh_auto_sync(window, backend);
    apply_startup_link(window);
}

/// An empty, too short or mismatched password never reaches the vault: failing
/// here avoids exposing the difference between an invalid and an incorrect password.
fn validate_password(password: &str, confirmation: &str, initialized: bool) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Some(lang::tr_args(
            "The master password needs at least {} characters.",
            &[&MIN_PASSWORD_LEN],
        ));
    }
    if !initialized && password != confirmation {
        return Some(lang::tr("The passwords do not match."));
    }
    None
}

pub fn apply_vault_status(window: &AppWindow, status: VaultStatus) {
    window.global::<VaultStore>().set_state(VaultState {
        initialized: status.initialized,
        locked: status.locked,
        recoverable: status.recoverable,
    });
}

/// Data that does not change while running: the binary's version and where the
/// vault keeps its files.
fn apply_environment(window: &AppWindow, backend: &Backend) {
    window
        .global::<ShellStore>()
        .set_version(env!("CARGO_PKG_VERSION").into());
    if let Ok(path) = backend.storage_path() {
        window.global::<ShellStore>().set_storage_path(path.into());
    }
}

/// Domain errors already come with context and without secrets; the UI only formats them.
pub fn report(error: &anyhow::Error) -> SharedString {
    format!("{error}").into()
}

/// An address passed on the command line — including the one the system hands
/// over when opening an `openptl://` link — opens the form already filled in. It
/// never connects by itself: a third party's link must not be able to point the
/// application at an arbitrary server without the user seeing and confirming it.
fn apply_startup_link(window: &AppWindow) {
    let Some(link) = deeplink::from_arguments(std::env::args()) else {
        return;
    };

    // Fills the screen and stops: it does not write to the vault and does
    // not connect. An address from outside must not point the application at
    // a server without the person seeing and confirming it.
    super::connection_editor_flow::open_with_draft(window, draft_from_link(&link));
}

/// Opens the vault by itself when a development password is configured. In
/// release `dev_unlock::password` always returns `None`, so this does nothing —
/// see `ui/dev_unlock.rs`.
fn try_dev_unlock(window: &AppWindow) {
    let Some(password) = dev_unlock::password() else {
        return;
    };
    window
        .global::<VaultStore>()
        .invoke_submitted(password.as_str().into(), password.as_str().into());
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
