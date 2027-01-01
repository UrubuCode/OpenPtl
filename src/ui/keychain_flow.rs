//! Keychain flow: list, create, edit and delete entries.
//!
//! Secrets leave the vault only to fill the edit form; the list carries only
//! name, type and date.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::connections_flow::{grid_columns, GRID_COLUMNS};
use super::ListSort;
use super::{AppWindow, KeychainDraft, KeychainGridRow, KeychainRow, KeychainStore, SelectOption};
use crate::backend::Backend;
use crate::lang;
use crate::libs::models::{KeychainEntry, KeychainEntryType, SecretString};
use crate::libs::ssh::certificate::is_certificate;
use crate::libs::ssh::keygen::KeyAlgorithm;

const KIND_PASSWORD: &str = "password";
const KIND_SSH_KEY: &str = "ssh_key";
const KIND_SECRET: &str = "secret";

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_listing(window, Arc::clone(&backend));
    let handle = window.as_weak();
    window
        .global::<KeychainStore>()
        .on_create_requested(move |kind| {
            if let Some(window) = handle.upgrade() {
                open_form(&window, draft_of_kind(&kind));
            }
        });

    let handle = window.as_weak();
    let editing = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_edit_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match editing.keychain_entry(&id) {
                Ok(entry) => open_form(&window, to_draft(&entry)),
                Err(error) => window
                    .global::<KeychainStore>()
                    .set_error(format!("{error}").into()),
            }
        });

    let handle = window.as_weak();
    let deleting = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_delete_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match deleting.keychain_delete(&id) {
                Ok(()) => refresh(&window, &deleting),
                Err(error) => window
                    .global::<KeychainStore>()
                    .set_error(format!("{error}").into()),
            }
        });

    let handle = window.as_weak();
    window.global::<KeychainStore>().on_form_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            close_form(&window);
        }
    });

    let handle = window.as_weak();
    let saving = Arc::clone(&backend);
    let listing = Arc::clone(&backend);
    window.global::<KeychainStore>().on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match saving.keychain_save(from_draft(&draft)) {
            Ok(_) => {
                close_form(&window);
                refresh(&window, &listing);
            }
            Err(error) => window
                .global::<KeychainStore>()
                .set_error(format!("{error}").into()),
        }
    });

    // Generates the pair and fills the OPEN draft, without saving: the user
    // still reviews the name and decides. The key goes through neither a file
    // nor the clipboard on its way to the vault.
    let handle = window.as_weak();
    let generator = Arc::clone(&backend);
    window.global::<KeychainStore>().on_key_generate_requested(
        move |algorithm, name, passphrase| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<KeychainStore>();
            // Two clicks while the first key is being produced would give two
            // keys, and the second would overwrite the first without warning.
            if store.get_generating() {
                return;
            }

            let Some(algorithm) = KeyAlgorithm::from_label(&algorithm) else {
                store.set_error(lang::tr("Unknown key algorithm").into());
                return;
            };

            // The comment identifies the key in the server's `authorized_keys`;
            // with no name, a generic label is better than empty.
            let comment = if name.trim().is_empty() {
                "openptl".to_string()
            } else {
                name.trim().to_string()
            };

            store.set_error(SharedString::new());
            store.set_generating(true);

            // Off the interface thread: RSA 4096 takes seconds, and done in
            // here it froze the whole window. The answer comes back through the
            // event loop, which is the only way to touch the globals.
            let deliver = handle.clone();
            generator.keychain_generate_key(
                algorithm,
                comment,
                passphrase.to_string(),
                move |outcome| {
                    let _ = deliver.upgrade_in_event_loop(move |window| {
                        let store = window.global::<KeychainStore>();
                        store.set_generating(false);
                        match outcome {
                            Ok(key) => {
                                let mut draft = store.get_draft();
                                draft.private_key = key.private_key.expose().into();
                                draft.public_key = key.public_key.clone().into();
                                draft.kind = KIND_SSH_KEY.into();
                                store.set_draft(draft);
                                store.set_generated(store.get_generated() + 1);
                                store.set_error(
                                    lang::tr_args(
                                        "Pair generated. Fingerprint: {}",
                                        &[&key.fingerprint],
                                    )
                                    .into(),
                                );
                            }
                            Err(error) => store.set_error(format!("{error}").into()),
                        }
                    });
                },
            );
        },
    );

    // Password and secret follow the same path as the key pair: they are born
    // here, from the system's source of randomness, and go straight into the
    // open draft. Neither is saved until the user clicks Save.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_password_generate_requested(move || {
            if let Some(window) = handle.upgrade() {
                let store = window.global::<KeychainStore>();
                let mut draft = store.get_draft();
                draft.password = facade.generate_password().expose().into();
                draft.kind = "password".into();
                store.set_draft(draft);
                store.set_generated(store.get_generated() + 1);
                store.set_error(SharedString::new());
            }
        });

    let handle = window.as_weak();
    window
        .global::<KeychainStore>()
        .on_secret_generate_requested(move || {
            if let Some(window) = handle.upgrade() {
                let store = window.global::<KeychainStore>();
                let mut draft = store.get_draft();
                // The secret lives in the same field as the password: to the vault
                // both are one protected value, and what separates them is the
                // `kind`.
                draft.password = backend.generate_secret().expose().into();
                draft.kind = "secret".into();
                store.set_draft(draft);
                store.set_generated(store.get_generated() + 1);
                store.set_error(SharedString::new());
            }
        });
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    match backend.keychain() {
        Ok(entries) => {
            let store = window.global::<KeychainStore>();
            // Ordered as the ENTRIES and not as the rows: `created_at` is
            // seconds here and a formatted date by the time it is a row, and
            // sorting "30/12/2026" as text puts the day before the year.
            let mut entries = entries;
            super::listing::order(
                &mut entries,
                store.get_sort(),
                |entry| entry.name.clone(),
                |entry| entry.created_at,
            );
            let rows = entries.iter().map(to_row).collect::<Vec<_>>();
            // One column IS the list: the same cards become full-width rows.
            let columns = if store.get_as_grid() { GRID_COLUMNS } else { 1 };
            let grid = grid_columns(rows.clone(), columns, |cells| KeychainGridRow { cells });
            store.set_grid(ModelRc::new(VecModel::from(grid)));
            store.set_rows(ModelRc::new(VecModel::from(rows)));

            // The same list feeds the key choice in the connection form, so the
            // user picks by name instead of typing an identifier.
            let options = entries
                .iter()
                .map(|entry| SelectOption {
                    id: entry.id.as_str().into(),
                    label: entry.name.as_str().into(),
                })
                .collect::<Vec<_>>();
            window
                .global::<KeychainStore>()
                .set_options(ModelRc::new(VecModel::from(options)));
        }
        Err(error) => window
            .global::<KeychainStore>()
            .set_error(format!("{error}").into()),
    }
}

fn open_form(window: &AppWindow, draft: KeychainDraft) {
    window.global::<KeychainStore>().set_draft(draft);
    window
        .global::<KeychainStore>()
        .set_error(SharedString::new());
    window.global::<KeychainStore>().set_form_open(true);
}

fn close_form(window: &AppWindow) {
    window.global::<KeychainStore>().set_form_open(false);
    window.global::<KeychainStore>().set_draft(empty_draft());
    window
        .global::<KeychainStore>()
        .set_error(SharedString::new());
}

fn to_row(entry: &KeychainEntry) -> KeychainRow {
    KeychainRow {
        id: entry.id.as_str().into(),
        name: entry.name.as_str().into(),
        kind: label_of(entry).into(),
        family: kind_of(&entry.entry_type).into(),
        created_at: format_timestamp(entry.created_at).into(),
    }
}

fn to_draft(entry: &KeychainEntry) -> KeychainDraft {
    KeychainDraft {
        id: entry.id.as_str().into(),
        name: entry.name.as_str().into(),
        kind: kind_of(&entry.entry_type).into(),
        password: entry
            .password
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        private_key: entry
            .private_key
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        public_key: entry.public_key.clone().unwrap_or_default().into(),
        passphrase: entry.passphrase.clone().unwrap_or_default().into(),
    }
}

fn empty_draft() -> KeychainDraft {
    draft_of_kind("")
}

/// A blank draft that opens the form on `kind`.
///
/// The kind arrives as a menu id from the screen. Anything that is not one of
/// the three opens on a password, instead of reaching the form as a kind it
/// has no tab for.
fn draft_of_kind(kind: &str) -> KeychainDraft {
    let kind = match kind {
        KIND_SSH_KEY => KIND_SSH_KEY,
        KIND_SECRET => KIND_SECRET,
        _ => KIND_PASSWORD,
    };
    KeychainDraft {
        kind: kind.into(),
        ..Default::default()
    }
}

fn from_draft(draft: &KeychainDraft) -> KeychainEntry {
    let entry_type = match draft.kind.as_str() {
        KIND_SSH_KEY => KeychainEntryType::SshKey,
        KIND_SECRET => KeychainEntryType::Secret,
        _ => KeychainEntryType::Password,
    };

    KeychainEntry {
        id: draft.id.to_string(),
        name: draft.name.trim().to_string(),
        entry_type,
        password: optional(&draft.password).map(SecretString::from),
        private_key: optional(&draft.private_key).map(SecretString::from),
        public_key: optional(&draft.public_key),
        passphrase: optional(&draft.passphrase),
        created_at: 0,
    }
}

fn kind_of(entry_type: &KeychainEntryType) -> &'static str {
    match entry_type {
        KeychainEntryType::Password => KIND_PASSWORD,
        KeychainEntryType::SshKey => KIND_SSH_KEY,
        KeychainEntryType::Secret => KIND_SECRET,
    }
}

fn label_of(entry: &KeychainEntry) -> String {
    let public = entry.public_key.as_deref().unwrap_or_default();
    match entry.entry_type {
        KeychainEntryType::SshKey if is_certificate(public) => lang::tr("SSH key with certificate"),
        KeychainEntryType::Password => lang::tr("Password"),
        KeychainEntryType::SshKey => lang::tr("SSH key"),
        KeychainEntryType::Secret => lang::tr("Secret"),
    }
}

/// Creation date in a readable local format; zero means "no record".
fn format_timestamp(seconds: i64) -> String {
    if seconds <= 0 {
        return String::new();
    }
    Utc.timestamp_opt(seconds, 0)
        .single()
        .map(|moment| moment.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}

fn optional(value: &SharedString) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// The order and the shape of the list. Both rebuild it and write nothing.
///
/// Stored before the rebuild, because `refresh` reads them back out of the
/// store: that is what keeps one place deciding them.
fn bind_listing(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let sorting = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_sort_chosen(move |sort: ListSort| {
            if let Some(window) = handle.upgrade() {
                window.global::<KeychainStore>().set_sort(sort);
                refresh(&window, &sorting);
            }
        });

    let handle = window.as_weak();
    window
        .global::<KeychainStore>()
        .on_view_chosen(move |as_grid| {
            if let Some(window) = handle.upgrade() {
                window.global::<KeychainStore>().set_as_grid(as_grid);
                refresh(&window, &backend);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{draft_of_kind, KIND_PASSWORD, KIND_SECRET, KIND_SSH_KEY};

    #[test]
    fn a_draft_opens_on_the_kind_that_was_asked_for() {
        assert_eq!(draft_of_kind(KIND_SSH_KEY).kind, KIND_SSH_KEY);
        assert_eq!(draft_of_kind(KIND_SECRET).kind, KIND_SECRET);
        assert_eq!(draft_of_kind(KIND_PASSWORD).kind, KIND_PASSWORD);
    }

    /// The form has a tab for three kinds and falls back to one of them for
    /// anything else, so an unknown id must not travel on as a fourth.
    #[test]
    fn an_unknown_kind_opens_on_a_password() {
        assert_eq!(draft_of_kind("").kind, KIND_PASSWORD);
        assert_eq!(draft_of_kind("certificate").kind, KIND_PASSWORD);
    }

    /// The "New entry" menu sends an id and Rust matches on it. An id that
    /// matches nothing is not an error anywhere: the entry would just open a
    /// password form, in silence, under a label that said "SSH key".
    #[test]
    fn the_new_entry_menu_sends_kinds_rust_knows() {
        let page = std::fs::read_to_string("ui/pages/keychain.slint")
            .expect("the keychain page went missing from the project");
        let menu = page
            .split("ToolNew {")
            .nth(1)
            .and_then(|rest| rest.split("clicked =>").next())
            .expect("the keychain page lost its New entry menu");

        let ids: Vec<&str> = menu
            .split("id: \"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();

        assert_eq!(ids, [KIND_PASSWORD, KIND_SSH_KEY, KIND_SECRET]);
    }
}
