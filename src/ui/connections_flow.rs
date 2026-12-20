//! Connections: the open folder's list, the form, the picker and the details
//! panel.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::bridge::report;
use super::groups_flow;
use super::mappers::{empty_draft, from_draft, to_draft, to_row};
use super::{
    AppWindow, ConnectionDraft, ConnectionGridRow, ConnectionRow, ConnectionStore, SessionStore,
};
use crate::backend::Backend;
use crate::libs::models::{ConnectionProfile, ConnectionProtocol};

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_connections(window, Arc::clone(&backend));
    bind_connection_filters(window, Arc::clone(&backend));
    bind_connection_picker(window, Arc::clone(&backend));
    bind_connection_detail(window, Arc::clone(&backend));
    bind_connection_form(window, backend);
}

/// Reloads everything that shows connections.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    refresh_list(window, backend);
    refresh_picker(window, backend);
}

/// The connection's folder in the form; with no connection, the one that is open.
fn put_in_group(
    draft: &mut ConnectionDraft,
    backend: &Backend,
    connection: Option<&str>,
    window: &AppWindow,
) {
    let Ok(tree) = backend.groups() else {
        return;
    };
    let group = match connection {
        Some(id) => tree.group_of(id).to_string(),
        None => groups_flow::current(window, &tree),
    };
    draft.group_label = tree.label(&group).into();
    draft.group_id = group.into();
}

fn bind_connections(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let clearing = Arc::clone(&backend);
    let store = window.global::<ConnectionStore>();
    store.on_clear_confirmed(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<ConnectionStore>();
        match clearing.connections_clear() {
            Ok(()) => {
                store.set_clear_error(SharedString::new());
                store.set_clear_open(false);
                refresh(&window, &clearing);
            }
            Err(error) => store.set_clear_error(report(&error)),
        }
    });

    let handle = window.as_weak();
    window
        .global::<ConnectionStore>()
        .on_delete_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match backend.connection_delete(&id) {
                Ok(()) => {
                    // The discovered platform was only a cache of this connection: without this
                    // the file would grow forever, keeping the server system of a server the user
                    // already deleted.
                    crate::libs::platform::store::forget(&id);
                    refresh(&window, &backend);
                }
                Err(error) => window
                    .global::<ConnectionStore>()
                    .set_form_error(report(&error)),
            }
        });
}

fn bind_connection_form(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let creating = Arc::clone(&backend);
    window
        .global::<ConnectionStore>()
        .on_create_requested(move || {
            if let Some(window) = handle.upgrade() {
                // Born in the folder that is open.
                let mut draft = empty_draft();
                put_in_group(&mut draft, &creating, None, &window);
                open_form(&window, draft);
            }
        });

    let handle = window.as_weak();
    let editing = Arc::clone(&backend);
    window
        .global::<ConnectionStore>()
        .on_edit_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match editing.connection(&id) {
                Ok(profile) => {
                    let mut draft = to_draft(&profile);
                    put_in_group(&mut draft, &editing, Some(&profile.id), &window);
                    open_form(&window, draft);
                }
                Err(error) => window
                    .global::<ConnectionStore>()
                    .set_form_error(report(&error)),
            }
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionStore>()
        .on_form_dismissed(move || {
            if let Some(window) = handle.upgrade() {
                close_form(&window);
            }
        });

    let handle = window.as_weak();
    window.global::<ConnectionStore>().on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let saved = backend
            .connection_save(from_draft(&draft))
            .and_then(|saved| backend.connection_place(&saved.id, &draft.group_id));
        match saved {
            Ok(_) => {
                close_form(&window);
                refresh(&window, &backend);
            }
            Err(error) => window
                .global::<ConnectionStore>()
                .set_form_error(report(&error)),
        }
    });
}

pub fn open_form(window: &AppWindow, draft: ConnectionDraft) {
    window.global::<ConnectionStore>().set_form_draft(draft);
    window
        .global::<ConnectionStore>()
        .set_form_error(SharedString::new());
    window.global::<ConnectionStore>().set_form_open(true);
}

fn close_form(window: &AppWindow) {
    window.global::<ConnectionStore>().set_form_open(false);
    window
        .global::<ConnectionStore>()
        .set_form_draft(empty_draft());
    window
        .global::<ConnectionStore>()
        .set_form_error(SharedString::new());
}

/// How many cards fit on a grid row.
pub const GRID_COLUMNS: usize = 3;

fn refresh_list(window: &AppWindow, backend: &Backend) {
    let profiles = match backend.connections() {
        Ok(profiles) => profiles,
        Err(error) => {
            window
                .global::<ConnectionStore>()
                .set_form_error(report(&error));
            return;
        }
    };

    // The counts describe the whole vault; the search and the filter only decide
    // what appears in the list.
    window
        .global::<ConnectionStore>()
        .set_total(profiles.len() as i32);

    let Ok(tree) = backend.groups() else {
        return;
    };
    let store = window.global::<ConnectionStore>();
    let query = store.get_query().to_lowercase();
    let filter = store.get_filter().to_string();
    let current = groups_flow::current(window, &tree);
    groups_flow::publish(window, &tree, &profiles, &current);
    let known = crate::libs::platform::store::load();

    // When searching, the whole vault counts: whoever searches does not remember where they saved it.
    let visible: Vec<ConnectionRow> = profiles
        .iter()
        .filter(|profile| !query.is_empty() || tree.group_of(&profile.id) == current)
        .filter(|profile| matches_filter(profile, &filter))
        .filter(|profile| matches_query(profile, &query))
        .map(|profile| to_row(profile, &tree, &known))
        .collect();

    window
        .global::<ConnectionStore>()
        .set_empty(visible.is_empty());
    window
        .global::<ConnectionStore>()
        .set_grid(ModelRc::new(VecModel::from(grid_of(visible))));
}

/// Groups the cards into rows. Slint's `for` walks a linear model and does not
/// know how to build columns, so the grid is built here.
fn grid_of(rows: Vec<ConnectionRow>) -> Vec<ConnectionGridRow> {
    grid_rows(rows, |cells| ConnectionGridRow { cells })
}

/// The same grouping, for any list of cards.
///
/// Keychain, logins and known hosts use the same grid of three, and each has its
/// own row struct because Slint has no generics. What they share is only the
/// slicing, and that is what lives here.
pub fn grid_rows<T, R>(rows: Vec<T>, wrap: impl Fn(ModelRc<T>) -> R) -> Vec<R>
where
    T: Clone + 'static,
{
    rows.chunks(GRID_COLUMNS)
        .map(|chunk| wrap(ModelRc::new(VecModel::from(chunk.to_vec()))))
        .collect()
}

/// Empty means all protocols.
fn matches_filter(profile: &ConnectionProfile, filter: &str) -> bool {
    match filter {
        "ssh" => profile.supports(ConnectionProtocol::Ssh),
        "sftp" => profile.supports(ConnectionProtocol::Sftp),
        _ => true,
    }
}

/// The search looks at name, host and user: it is by one of them that someone
/// looks for a server.
fn matches_query(profile: &ConnectionProfile, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    profile.name.to_lowercase().contains(query)
        || profile.host.to_lowercase().contains(query)
        || profile.username.to_lowercase().contains(query)
}

/// Search and filter only rebuild the list; nothing is written to the vault.
fn bind_connection_filters(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let searching = Arc::clone(&backend);
    window
        .global::<ConnectionStore>()
        .on_query_changed(move |_| {
            if let Some(window) = handle.upgrade() {
                refresh_list(&window, &searching);
            }
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionStore>()
        .on_filter_changed(move |_| {
            if let Some(window) = handle.upgrade() {
                refresh_list(&window, &backend);
            }
        });
}

/// Choice of the connection that becomes a block in the workspace. The list is
/// the same as the vault's, filtered only by the picker's own search.
fn bind_connection_picker(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let searching = Arc::clone(&backend);
    window
        .global::<ConnectionStore>()
        .on_picker_query_changed(move |_| {
            if let Some(window) = handle.upgrade() {
                refresh_picker(&window, &searching);
            }
        });

    let handle = window.as_weak();
    window
        .global::<ConnectionStore>()
        .on_picker_picked(move |id| {
            if let Some(window) = handle.upgrade() {
                window.global::<SessionStore>().invoke_connect_requested(id);
            }
        });
    let _ = backend;
}

fn refresh_picker(window: &AppWindow, backend: &Backend) {
    let (Ok(profiles), Ok(tree)) = (backend.connections(), backend.groups()) else {
        return;
    };
    let query = window
        .global::<ConnectionStore>()
        .get_picker_query()
        .to_lowercase();

    let known = crate::libs::platform::store::load();
    let rows = profiles
        .iter()
        .filter(|profile| matches_query(profile, &query))
        .map(|profile| to_row(profile, &tree, &known))
        .collect::<Vec<_>>();
    window
        .global::<ConnectionStore>()
        .set_picker_rows(ModelRc::new(VecModel::from(rows)));
}

/// Clicking a card opens the details panel with the profile's actions.
fn bind_connection_detail(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window.global::<ConnectionStore>().on_opened(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let (Ok(profile), Ok(tree)) = (backend.connection(&id), backend.groups()) else {
            return;
        };
        window.global::<ConnectionStore>().set_detail_row(to_row(
            &profile,
            &tree,
            &crate::libs::platform::store::load(),
        ));
        window.global::<ConnectionStore>().set_detail_open(true);
    });
}
