//! Connection folders: browse, create, move and delete.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::connections_flow::{refresh, GRID_COLUMNS};
use super::{AppWindow, GroupDraft, GroupGridRow, GroupRow, GroupStore, SelectOption};
use crate::backend::Backend;
use crate::libs::groups::{GroupTree, ROOT};
use crate::libs::models::{ConnectionProfile, Group};

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<GroupStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_opened(move |id| {
        if let Some(window) = handle.upgrade() {
            window.global::<GroupStore>().set_current(id);
            refresh(&window, &facade);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_create_requested(move || {
        if let Some(window) = handle.upgrade() {
            let parent = window.global::<GroupStore>().get_current();
            let group = Group {
                parent_id: parent.to_string(),
                ..Group::default()
            };
            open_form(&window, &facade, &group);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_edit_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            let found = facade.groups().ok().and_then(|tree| tree.get(&id).cloned());
            if let Some(group) = found {
                open_form(&window, &facade, &group);
            }
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<GroupStore>();
        let saved = facade.group_save(Group {
            id: draft.id.to_string(),
            name: draft.name.to_string(),
            parent_id: draft.parent_id.to_string(),
            created_at: 0,
            color: draft.color.to_string(),
            icon: draft.icon.to_string(),
        });
        match saved {
            Ok(_) => {
                store.set_form_open(false);
                refresh(&window, &facade);
            }
            Err(error) => store.set_form_error(error.to_string().into()),
        }
    });

    let handle = window.as_weak();
    store.on_form_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            window.global::<GroupStore>().set_form_open(false);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_delete_confirmed(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<GroupStore>();
        store.set_delete_open(false);
        // The open folder disappears: the screen goes up along with what was
        // in it.
        let parent = facade.groups().ok();
        let parent = parent.and_then(|tree| Some(tree.get(&id)?.parent_id.clone()));
        if facade.group_delete(&id).is_ok() && store.get_current() == id {
            store.set_current(parent.unwrap_or_default().into());
        }
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    store.on_connection_moved(move |connection, group| {
        if let Some(window) = handle.upgrade() {
            let _ = backend.connection_place(&connection, &group);
            refresh(&window, &backend);
        }
    });
}

fn open_form(window: &AppWindow, backend: &Backend, group: &Group) {
    let Ok(tree) = backend.groups() else {
        return;
    };
    let store = window.global::<GroupStore>();
    // A folder does not fit inside itself, or inside what is already in it.
    let allowed = |id: &str| group.id.is_empty() || !tree.is_within(id, &group.id);
    store.set_form_options(options(&tree, allowed));
    store.set_draft(GroupDraft {
        id: group.id.as_str().into(),
        name: group.name.as_str().into(),
        parent_id: group.parent_id.as_str().into(),
        parent_label: tree.label(&group.parent_id).into(),
        color: group.color.as_str().into(),
        icon: group.icon.as_str().into(),
    });
    store.set_form_error(SharedString::new());
    store.set_form_open(true);
}

fn options(tree: &GroupTree, allowed: impl Fn(&str) -> bool) -> ModelRc<SelectOption> {
    let groups = tree.all().into_iter().filter(|group| allowed(&group.id));
    let options = groups.map(|group| SelectOption {
        id: group.id.as_str().into(),
        label: tree.label(&group.id).into(),
    });
    ModelRc::new(VecModel::from_iter(options))
}

/// The open folder, or the root if it no longer exists: another device deleted
/// it, or the vault is a different one.
pub fn current(window: &AppWindow, tree: &GroupTree) -> String {
    let store = window.global::<GroupStore>();
    let id = store.get_current().to_string();
    if id != ROOT && tree.get(&id).is_none() {
        store.set_current(ROOT.into());
        return ROOT.into();
    }
    id
}

/// Shows the folders inside `current`, the path to it and the destination
/// options.
pub fn publish(
    window: &AppWindow,
    tree: &GroupTree,
    profiles: &[ConnectionProfile],
    current: &str,
) {
    let row = |group: &Group| {
        let inside =
            |profile: &&ConnectionProfile| tree.is_within(tree.group_of(&profile.id), &group.id);
        GroupRow {
            id: group.id.as_str().into(),
            name: group.name.as_str().into(),
            count: profiles.iter().filter(inside).count() as i32,
            color: group.color.as_str().into(),
            icon: group.icon.as_str().into(),
        }
    };
    let store = window.global::<GroupStore>();
    let path: Vec<GroupRow> = tree.path(current).into_iter().map(row).collect();
    store.set_path(ModelRc::new(VecModel::from(path)));
    let children: Vec<GroupRow> = tree.children(current).into_iter().map(row).collect();
    let grid = children.chunks(GRID_COLUMNS).map(|chunk| GroupGridRow {
        cells: ModelRc::new(VecModel::from(chunk.to_vec())),
    });
    store.set_grid(ModelRc::new(VecModel::from_iter(grid)));
    store.set_options(options(tree, |_| true));
}
