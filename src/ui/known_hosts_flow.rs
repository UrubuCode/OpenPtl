//! Known hosts flow: list and revoke.
//!
//! Revoking is not just deleting a line from the working file: the content
//! has to go back to protected storage, otherwise the revocation is lost at
//! the next unlock of the vault.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::connections_flow::{grid_columns, GRID_COLUMNS};
use super::{AppWindow, KnownHostGridRow, KnownHostRow, KnownHostsStore};
use crate::backend::Backend;
use crate::libs::models::KnownHostEntry;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_listing(window, Arc::clone(&backend));

    let handle = window.as_weak();
    window
        .global::<KnownHostsStore>()
        .on_remove_requested(move |line_raw| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match backend.known_host_remove(&line_raw) {
                Ok(()) => refresh(&window, &backend),
                Err(error) => window
                    .global::<KnownHostsStore>()
                    .set_message(format!("{error}").into()),
            }
        });
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    match backend.known_hosts() {
        Ok(entries) => {
            let path = entries
                .first()
                .map(|entry| entry.path.as_str())
                .unwrap_or_default();
            window.global::<KnownHostsStore>().set_path(path.into());

            let store = window.global::<KnownHostsStore>();
            // By host, which is what somebody looking for one reads. No date
            // to give: an entry is host, port, key type and fingerprint, and
            // nothing that says when — so the menu offers neither date order.
            let mut entries = entries;
            super::listing::order(
                &mut entries,
                store.get_sort(),
                |entry| entry.host.clone(),
                |_| 0,
            );
            let rows = entries.iter().map(to_row).collect::<Vec<_>>();
            // One column IS the list: the same cards become full-width rows.
            let columns = if store.get_as_grid() { GRID_COLUMNS } else { 1 };
            let grid = grid_columns(rows.clone(), columns, |cells| KnownHostGridRow { cells });
            store.set_grid(ModelRc::new(VecModel::from(grid)));
            store.set_rows(ModelRc::new(VecModel::from(rows)));
        }
        Err(error) => window
            .global::<KnownHostsStore>()
            .set_message(format!("{error}").into()),
    }
}

fn to_row(entry: &KnownHostEntry) -> KnownHostRow {
    KnownHostRow {
        host: entry.host.as_str().into(),
        port: entry.port.to_string().into(),
        key_type: entry.key_type.as_str().into(),
        fingerprint: entry.fingerprint.as_str().into(),
        line_raw: entry.line_raw.as_str().into(),
        path: entry.path.as_str().into(),
    }
}

/// The order and the shape of the list. Both rebuild it and write nothing.
///
/// Stored before the rebuild, because `refresh` reads them back out of the
/// store: that is what keeps one place deciding them.
fn bind_listing(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let sorting = Arc::clone(&backend);
    window
        .global::<KnownHostsStore>()
        .on_sort_chosen(move |sort| {
            if let Some(window) = handle.upgrade() {
                window.global::<KnownHostsStore>().set_sort(sort);
                refresh(&window, &sorting);
            }
        });

    let handle = window.as_weak();
    window
        .global::<KnownHostsStore>()
        .on_view_chosen(move |as_grid| {
            if let Some(window) = handle.upgrade() {
                window.global::<KnownHostsStore>().set_as_grid(as_grid);
                refresh(&window, &backend);
            }
        });
}
