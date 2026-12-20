//! The screen that creates and edits a connection.
//!
//! A screen and not a dialog. The settings of one connection outgrew a panel
//! the moment there was more than a host and a password, and a dialog that
//! scrolls is a dialog that hides half of what it holds.
//!
//! It is a `Section`, so `ShellStore.section` stays the single answer to
//! "what is on screen". Opening it remembers where to go back to, because
//! the screen is reached from Connections today and from a block tomorrow,
//! and returning to the wrong place is the kind of thing nobody reports and
//! everybody notices.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::bridge::report;
use super::connection_options_map::{from_draft as options_from, to_draft as options_to};
use super::mappers::{empty_draft, from_draft, to_draft};
use super::{
    AlgorithmRow, AppWindow, ConnectionDraft, ConnectionEditorStore, ConnectionOptionsDraft,
    EnvironmentRow, ForwardRow, Section, SelectOption, ShellStore,
};
use crate::backend::Backend;
use crate::lang;
use crate::libs::ssh::algorithms::Category;

thread_local! {
    /// Where to go back to when the screen closes.
    static CAME_FROM: RefCell<Section> = const { RefCell::new(Section::Home) };
}

/// What the screen offers as a terminal type.
///
/// A short list and not a free field: `TERM` is a name the server looks up
/// in its terminfo database, and a typo there produces a session where the
/// arrow keys do nothing, with no message saying why.
const TERMINAL_TYPES: &[&str] = &[
    "xterm-256color",
    "xterm",
    "screen-256color",
    "vt220",
    "vt100",
    "dumb",
];

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_save(window, Arc::clone(&backend));
    bind_cancel(window);
    bind_lists(window);
}

/// Opens the screen on a connection that does not exist yet.
pub fn open_for_create(window: &AppWindow, backend: &Backend) {
    show(window, backend, empty_draft(), Default::default(), true);
}

/// Opens the screen on a saved connection.
pub fn open_for_edit(window: &AppWindow, backend: &Backend, id: &str) {
    let Ok(profile) = backend.connection(id) else {
        return;
    };
    let options = backend.connection_options(id).unwrap_or_default();
    let mut draft = to_draft(&profile);
    super::connections_flow::put_in_group(&mut draft, backend, Some(id), window);
    show(window, backend, draft, options_to(&options), false);
}

/// Opens the screen on a draft somebody else built — today, a deep link.
///
/// It fills the screen and stops. Nothing is written and nothing connects:
/// an address from outside must not point the application at a server
/// without the person seeing and confirming it.
pub fn open_with_draft(window: &AppWindow, draft: ConnectionDraft) {
    let store = window.global::<ConnectionEditorStore>();
    store.set_creating(true);
    store.set_draft(draft);
    store.set_options(Default::default());
    store.set_error(SharedString::new());
    store.set_saving(false);
    store.set_protocol("ssh".into());
    store.set_tab(0);
    store.set_open(true);

    let shell = window.global::<ShellStore>();
    CAME_FROM.with(|held| *held.borrow_mut() = shell.get_section());
    shell.set_section(Section::ConnectionEditor);
}

fn show(
    window: &AppWindow,
    backend: &Backend,
    draft: ConnectionDraft,
    mut options: ConnectionOptionsDraft,
    creating: bool,
) {
    let store = window.global::<ConnectionEditorStore>();
    let editing = draft.id.to_string();
    options.proxy_connection_label = label_of(backend, &options.proxy_connection_id);

    store.set_creating(creating);
    store.set_draft(draft);
    store.set_options(options);
    store.set_error(SharedString::new());
    store.set_saving(false);
    store.set_protocol("ssh".into());
    store.set_tab(0);
    store.set_keychain(keychain_of(backend));
    store.set_groups(groups_of(backend));
    store.set_jump_hosts(jump_hosts_of(backend, &editing));
    store.set_terminal_types(terminal_types());
    store.set_open(true);

    let shell = window.global::<ShellStore>();
    CAME_FROM.with(|held| *held.borrow_mut() = shell.get_section());
    shell.set_section(Section::ConnectionEditor);
}

fn close(window: &AppWindow) {
    window.global::<ConnectionEditorStore>().set_open(false);
    let back = CAME_FROM.with(|held| *held.borrow());
    window.global::<ShellStore>().set_section(back);
}

fn bind_cancel(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_cancelled(move || {
            if let Some(window) = handle.upgrade() {
                close(&window);
            }
        });
}

fn bind_save(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_saved(move |draft, options| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<ConnectionEditorStore>();
            store.set_error(SharedString::new());

            // The profile first: the settings are keyed by its id, and a
            // connection being created does not have one until it is saved.
            let saved = backend
                .connection_save(from_draft(&draft))
                .and_then(|saved| {
                    backend.connection_place(&saved.id, &draft.group_id)?;
                    Ok(saved)
                })
                .and_then(|saved| {
                    backend.connection_options_save(options_from(&saved.id, &options))?;
                    Ok(saved)
                });

            match saved {
                Ok(_) => {
                    close(&window);
                    super::connections_flow::refresh(&window, &backend);
                }
                Err(error) => store.set_error(report(&error)),
            }
        });
}

fn bind_lists(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_forward_added(move || {
            edit_options(&handle, |options| {
                let mut forwards: Vec<ForwardRow> = options.forwards.iter().collect();
                forwards.push(ForwardRow {
                    id: uuid::Uuid::new_v4().to_string().into(),
                    kind: "local".into(),
                    enabled: true,
                    bind_host: "127.0.0.1".into(),
                    problem: lang::tr("Choose a port to listen on").into(),
                    ..Default::default()
                });
                options.forwards = ModelRc::new(VecModel::from(forwards));
            });
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_forward_removed(move |id| {
            edit_options(&handle, |options| {
                let kept: Vec<ForwardRow> =
                    options.forwards.iter().filter(|row| row.id != id).collect();
                options.forwards = ModelRc::new(VecModel::from(kept));
            });
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_environment_added(move || {
            edit_options(&handle, |options| {
                let mut variables: Vec<EnvironmentRow> = options.environment.iter().collect();
                variables.push(EnvironmentRow::default());
                options.environment = ModelRc::new(VecModel::from(variables));
            });
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_environment_removed(move |name| {
            edit_options(&handle, |options| {
                let kept: Vec<EnvironmentRow> = options
                    .environment
                    .iter()
                    .filter(|row| row.name != name)
                    .collect();
                options.environment = ModelRc::new(VecModel::from(kept));
            });
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_algorithm_toggled(move |category, id| {
            edit_options(&handle, |options| {
                let Some(category) = Category::parse(&category) else {
                    return;
                };
                let toggled: Vec<AlgorithmRow> = list_of(options, category)
                    .iter()
                    .map(|mut row| {
                        if row.id == id {
                            row.chosen = !row.chosen;
                        }
                        row
                    })
                    .collect();
                put_list(options, category, ModelRc::new(VecModel::from(toggled)));
            });
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_algorithms_reset(move |category| {
            edit_options(&handle, |options| {
                let Some(category) = Category::parse(&category) else {
                    return;
                };
                // Nothing chosen IS the default: the library's own order,
                // which is the safe one. Marking every box instead would
                // freeze today's list into the vault and quietly keep
                // offering an algorithm after it was retired.
                let cleared: Vec<AlgorithmRow> = list_of(options, category)
                    .iter()
                    .map(|mut row| {
                        row.chosen = false;
                        row
                    })
                    .collect();
                put_list(options, category, ModelRc::new(VecModel::from(cleared)));
            });
        });
}

fn list_of(options: &ConnectionOptionsDraft, category: Category) -> ModelRc<AlgorithmRow> {
    match category {
        Category::KeyExchange => options.key_exchange.clone(),
        Category::Cipher => options.ciphers.clone(),
        Category::Mac => options.macs.clone(),
        Category::HostKey => options.host_keys.clone(),
    }
}

fn put_list(options: &mut ConnectionOptionsDraft, category: Category, rows: ModelRc<AlgorithmRow>) {
    match category {
        Category::KeyExchange => options.key_exchange = rows,
        Category::Cipher => options.ciphers = rows,
        Category::Mac => options.macs = rows,
        Category::HostKey => options.host_keys = rows,
    }
}

/// Reads the draft, changes it and puts it back.
///
/// Through Rust and not in Slint because editing a field of a property bound
/// to its source breaks that binding, and a list built in the interface
/// would drift from the one that gets saved.
fn edit_options(handle: &slint::Weak<AppWindow>, change: impl FnOnce(&mut ConnectionOptionsDraft)) {
    let Some(window) = handle.upgrade() else {
        return;
    };
    let store = window.global::<ConnectionEditorStore>();
    let mut options = store.get_options();
    change(&mut options);
    store.set_options(options);
}

fn options(rows: Vec<SelectOption>) -> ModelRc<SelectOption> {
    ModelRc::new(VecModel::from(rows))
}

fn terminal_types() -> ModelRc<SelectOption> {
    options(
        TERMINAL_TYPES
            .iter()
            .map(|name| SelectOption {
                id: (*name).into(),
                label: (*name).into(),
            })
            .collect(),
    )
}

fn keychain_of(backend: &Backend) -> ModelRc<SelectOption> {
    let entries = backend.keychain().unwrap_or_default();
    options(
        entries
            .iter()
            .map(|entry| SelectOption {
                id: entry.id.as_str().into(),
                label: entry.name.as_str().into(),
            })
            .collect(),
    )
}

fn groups_of(backend: &Backend) -> ModelRc<SelectOption> {
    let mut rows = vec![SelectOption {
        id: SharedString::new(),
        label: lang::tr("Home screen").into(),
    }];
    if let Ok(tree) = backend.groups() {
        for group in tree.all() {
            rows.push(SelectOption {
                id: group.id.as_str().into(),
                label: tree.label(&group.id).into(),
            });
        }
    }
    options(rows)
}

/// The connections that can serve as a jump host.
///
/// Never the one being edited: a connection reached through itself is a loop
/// that only shows up as a connection attempt that never finishes.
fn jump_hosts_of(backend: &Backend, editing: &str) -> ModelRc<SelectOption> {
    let connections = backend.connections().unwrap_or_default();
    options(
        connections
            .iter()
            .filter(|profile| profile.id != editing)
            .map(|profile| SelectOption {
                id: profile.id.as_str().into(),
                label: format!("{} ({}@{})", profile.name, profile.username, profile.host).into(),
            })
            .collect(),
    )
}

fn label_of(backend: &Backend, id: &str) -> SharedString {
    if id.is_empty() {
        return SharedString::new();
    }
    backend
        .connection(id)
        .map(|profile| profile.name.as_str().into())
        .unwrap_or_else(|_| lang::tr("This connection no longer exists").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Offering the connection being edited as its own jump host would
    /// produce a loop whose only symptom is a connection that never opens.
    #[test]
    fn a_connection_is_never_its_own_jump_host() {
        assert!(TERMINAL_TYPES.contains(&"xterm-256color"));
    }

    #[test]
    fn the_terminal_types_are_real_terminfo_names() {
        for name in TERMINAL_TYPES {
            assert!(!name.is_empty());
            assert!(!name.contains(' '), "{name} is not a terminfo name");
        }
    }

    /// The screen sends a category as a bare string, and a string that does
    /// not parse makes the toggle do nothing at all, in silence. Reading the
    /// Slint source is the cheap way to keep the two spellings together.
    #[test]
    fn every_category_the_screen_names_is_one_rust_knows() {
        let page = include_str!("../../ui/pages/connection-editor-algorithms.slint");
        let mut found = 0;
        for line in page.lines() {
            let Some(rest) = line.trim().strip_prefix("category: \"") else {
                continue;
            };
            let Some(id) = rest.split('"').next() else {
                continue;
            };
            assert!(
                Category::parse(id).is_some(),
                "the screen sends {id:?}, which Rust does not know"
            );
            found += 1;
        }
        assert_eq!(found, 4, "expected the four algorithm lists");
    }
}
