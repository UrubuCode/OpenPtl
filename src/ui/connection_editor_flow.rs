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

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::bridge::report;
use super::connection_editor_rail::{self as rail, RailState};
use super::connection_options_map::{from_draft as options_from, to_draft as options_to, Refused};
use super::mappers::{empty_draft, from_draft, to_draft};
use super::{
    AppWindow, ConnectionDraft, ConnectionEditorStore, ConnectionOptionsDraft, Section,
    SelectOption, ShellStore,
};
use crate::backend::Backend;
use crate::lang;
use crate::libs::models::ConnectionProfile;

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
    bind_navigation(window);
    super::connection_editor_lists::bind_lists(window);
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
    start_fresh(&store, draft, Default::default());
    store.set_open(true);
    remember_origin(window);
}

/// What every opening resets: the section, the pointer at a row, the error.
///
/// Creation must open on `general`, and a screen that kept the section of
/// the last connection edited would open in the middle of something else.
fn start_fresh(
    store: &ConnectionEditorStore<'_>,
    draft: ConnectionDraft,
    options: ConnectionOptionsDraft,
) {
    store.set_section("general".into());
    store.set_highlight(SharedString::new());
    store.set_error(SharedString::new());
    store.set_error_field(SharedString::new());
    store.set_saving(false);
    let defaults = rail::defaults();
    store.set_keepalive_default(defaults.keepalive);
    store.set_connect_timeout_default(defaults.connect_timeout);
    store.set_sftp_requests_default(defaults.sftp_requests);
    store.set_sftp_block_default(defaults.sftp_block);
    store.set_sftp_timeout_default(defaults.sftp_timeout);
    publish_rail(store, &draft, &options);
    store.set_draft(draft);
    store.set_options(options);
}

fn remember_origin(window: &AppWindow) {
    let shell = window.global::<ShellStore>();
    CAME_FROM.with(|held| *held.borrow_mut() = shell.get_section());
    shell.set_section(Section::ConnectionEditor);
}

/// Rebuilds the rail from a draft and its settings.
fn publish_rail(
    store: &ConnectionEditorStore<'_>,
    draft: &ConnectionDraft,
    options: &ConnectionOptionsDraft,
) {
    store.set_rail(rail::build(&RailState {
        draft,
        options,
        use_ssh: draft.use_ssh,
        use_sftp: draft.use_sftp,
    }));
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
    start_fresh(&store, draft, options);
    store.set_keychain(keychain_of(backend));
    store.set_groups(groups_of(backend));
    store.set_jump_hosts(jump_hosts_of(backend, &editing));
    store.set_terminal_types(terminal_types());
    store.set_open(true);
    remember_origin(window);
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

/// The rail's two gestures.
///
/// A protocol switch edits the STORE's draft, which is what the sections
/// write into and what Save hands back, so what has been typed survives. The
/// page does not reseed on a draft change — only when it opens — which is
/// what makes that safe.
fn bind_navigation(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_section_chosen(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<ConnectionEditorStore>();
            store.set_section(id);
            store.set_highlight(SharedString::new());
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionEditorStore>()
        .on_protocol_toggled(move |protocol, on| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<ConnectionEditorStore>();
            let mut draft = store.get_draft();
            match protocol.as_str() {
                "ssh" => draft.use_ssh = on,
                "sftp" => draft.use_sftp = on,
                _ => return,
            }
            publish_rail(&store, &draft, &store.get_options());
            store.set_draft(draft);
        });
}

/// What stops a draft from being saved before the options are even read.
fn refusal_of(draft: &ConnectionDraft) -> Option<Refused> {
    let missing = |field: &'static str, text: &str| Refused {
        field,
        message: text.to_string(),
    };
    if !draft.use_ssh && !draft.use_sftp {
        return Some(missing(
            "protocol",
            &lang::tr("Turn on SSH or SFTP: a connection with neither has nothing to open."),
        ));
    }
    if draft.name.trim().is_empty() {
        return Some(missing("name", &lang::tr("Give the connection a name.")));
    }
    if draft.host.trim().is_empty() {
        return Some(missing("host", &lang::tr("Enter the server's address.")));
    }
    if draft.username.trim().is_empty() {
        return Some(missing(
            "username",
            &lang::tr("Enter the user to sign in as."),
        ));
    }
    None
}

/// Shows why a save was refused and takes the person to the section that
/// holds the field, because an error about a setting they cannot see is one
/// they cannot act on.
fn show_refusal(store: &ConnectionEditorStore<'_>, refused: Refused) {
    if let Some(section) = rail::section_of(refused.field) {
        store.set_section(section.into());
    }
    store.set_error_field(refused.field.into());
    store.set_error(refused.message.into());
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
            store.set_error_field(SharedString::new());
            // The page's copy is the freshest, so the rail follows it.
            publish_rail(&store, &draft, &options);

            if let Some(refused) = refusal_of(&draft) {
                return show_refusal(&store, refused);
            }
            // Read before anything is written: the settings are keyed by the
            // profile's id, which a new connection only has after saving, but
            // whether they can be taken does not depend on it.
            if let Err(refused) = options_from("", &options) {
                return show_refusal(&store, refused);
            }

            // The profile first: the settings are keyed by its id.
            let saved = backend
                .connection_save(from_draft(&draft))
                .and_then(|saved| {
                    backend.connection_place(&saved.id, &draft.group_id)?;
                    Ok(saved)
                })
                .and_then(|saved| match options_from(&saved.id, &options) {
                    Ok(model) => backend.connection_options_save(model).map(|_| saved),
                    Err(_) => Ok(saved),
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
    options(jump_hosts_excluding(&connections, editing))
}

fn jump_hosts_excluding(connections: &[ConnectionProfile], editing: &str) -> Vec<SelectOption> {
    connections
        .iter()
        .filter(|profile| profile.id != editing)
        .map(|profile| SelectOption {
            id: profile.id.as_str().into(),
            label: format!("{} ({}@{})", profile.name, profile.username, profile.host).into(),
        })
        .collect()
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
        let profile = |id: &str| ConnectionProfile {
            id: id.to_string(),
            ..Default::default()
        };
        let all = [profile("a"), profile("b")];
        let offered: Vec<String> = jump_hosts_excluding(&all, "a")
            .iter()
            .map(|option| option.id.to_string())
            .collect();
        assert_eq!(offered, ["b"]);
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
                crate::libs::ssh::algorithms::Category::parse(id).is_some(),
                "the screen sends {id:?}, which Rust does not know"
            );
            found += 1;
        }
        assert_eq!(found, 4, "expected the four algorithm lists");
    }
}
