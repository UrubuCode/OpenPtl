//! Adding, removing and choosing rows in the connection screen's lists.
//!
//! Through Rust and not in Slint: the id of a new row and the check on an
//! unfinished one are the domain's to decide, and a list built in the
//! interface would drift from the one that gets saved.

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{
    AlgorithmRow, AppWindow, ConnectionEditorStore, ConnectionOptionsDraft, EnvironmentRow,
    ForwardRow,
};
use crate::lang;
use crate::libs::ssh::algorithms::Category;

pub fn bind_lists(window: &AppWindow) {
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
                let mut rows: Vec<EnvironmentRow> = options.environment.iter().collect();
                without_first_named(&mut rows, &name);
                options.environment = ModelRc::new(VecModel::from(rows));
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

/// Drops the first row with this name and leaves the rest.
///
/// Every row with the name would be wrong: a blank row is named "", so one
/// click on a blank row removed all of them.
fn without_first_named(rows: &mut Vec<EnvironmentRow>, name: &str) {
    if let Some(at) = rows.iter().position(|row| row.name == name) {
        rows.remove(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> EnvironmentRow {
        EnvironmentRow {
            name: name.into(),
            value: Default::default(),
        }
    }

    #[test]
    fn removing_a_blank_row_removes_one_blank_row() {
        let mut rows = vec![row(""), row("A"), row("")];
        without_first_named(&mut rows, "");
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["A", ""]);
    }
}
