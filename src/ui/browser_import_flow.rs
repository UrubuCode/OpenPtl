//! Import passwords from a browser: choose, teach, check and save.
//!
//! Four steps because the third belongs to someone else: between "open the
//! browser" and "read the file" the user is the one working, and the screen has
//! to wait without pretending it is doing something.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, BrowserImportStore, ImportBrowserRow, ImportStep, ImportedLoginRow};
use crate::backend::{Backend, ImportOutcome, ImportPlan};
use crate::lang;

thread_local! {
    /// The preview stays here between checking and saving.
    ///
    /// It does not go to the Slint global because it carries the passwords: what the
    /// screen receives is only title, site and username. `CLAUDE.md` says lists carry
    /// a summary, and the secret leaves the vault only to fill a form.
    static PLAN: RefCell<Option<ImportPlan>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<BrowserImportStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_open_requested(move || {
        if let Some(window) = handle.upgrade() {
            let store = window.global::<BrowserImportStore>();
            let rows: Vec<ImportBrowserRow> = facade
                .browsers_installed()
                .into_iter()
                .map(|found| ImportBrowserRow {
                    id: found.id.into(),
                    label: found.label.into(),
                })
                .collect();
            store.set_browsers(ModelRc::new(VecModel::from(rows)));
            reset(&store);
            store.set_open(true);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_browser_chosen(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        let Some(found) = facade
            .browsers_installed()
            .into_iter()
            .find(|item| id == item.id)
        else {
            store.set_error(lang::tr("This browser is no longer installed").into());
            return;
        };

        let steps: Vec<SharedString> = found.steps.iter().map(SharedString::from).collect();

        // The address goes to the clipboard because Chromium does NOT accept an
        // internal page on the command line — and that is its defence, not a defect of
        // ours. Pasting is the only way, so at least nobody has to type it.
        super::clipboard::copy(&found.passwords_url);
        store.set_chosen_label(found.label.as_str().into());
        store.set_steps(ModelRc::new(VecModel::from(steps)));
        store.set_step(ImportStep::Steps);

        // Failing to open does not stop anything: the person reaches the page alone,
        // and the step by step stays on screen.
        if let Err(error) = facade.browser_open(&id) {
            store.set_error(format!("{error}").into());
        } else {
            store.set_error(SharedString::new());
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_file_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(path) = pick_csv() else {
            return;
        };
        read_file(&window, &facade, path);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_import_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        if store.get_busy() {
            return;
        }

        // Leaves the `thread_local` by value: the write happens on another thread, and
        // leaving the copy with the passwords here would only lengthen the time they
        // exist in the clear.
        let Some(plan) = PLAN.with(|slot| slot.borrow_mut().take()) else {
            return;
        };
        store.set_busy(true);
        store.set_progress_done(0);
        store.set_progress_total(plan.fresh() as i32);
        store.set_progress_label(lang::tr("Preparing…").into());

        let stepping = handle.clone();
        let deliver = handle.clone();
        let opened = Arc::clone(&facade);
        facade.browser_csv_import_async(
            plan,
            move |done, total| {
                // Comes from the writing thread: touching a Slint global from outside the event
                // loop is the mistake Slint does not forgive.
                let _ = stepping.upgrade_in_event_loop(move |window| {
                    let store = window.global::<BrowserImportStore>();
                    store.set_progress_done(done as i32);
                    // The last step is the write to the vault, which is a single one and has no
                    // steps: saying its name keeps the bar from looking stuck at the end.
                    store.set_progress_label(if done >= total {
                        lang::tr("Saving to the vault…").into()
                    } else {
                        SharedString::from(lang::tr("Preparing…"))
                    });
                });
            },
            move |saved| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    let store = window.global::<BrowserImportStore>();
                    store.set_busy(false);
                    match saved {
                        Ok(outcome) => {
                            store.set_summary(summary_of(&outcome).into());
                            store.set_step(ImportStep::Done);
                            store.set_error(SharedString::new());
                            super::site_logins_flow::refresh(&window, &opened);
                        }
                        Err(error) => store.set_error(format!("{error}").into()),
                    }
                });
            },
        );
    });

    let handle = window.as_weak();
    store.on_file_remove_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<BrowserImportStore>();
        let path = store.get_file_path().to_string();
        match std::fs::remove_file(&path) {
            Ok(()) => {
                store.set_file_removed(true);
                store.set_error(SharedString::new());
            }
            Err(error) => store.set_error(lang::tr_args("Could not delete: {}", &[&error]).into()),
        }
    });

    let handle = window.as_weak();
    store.on_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            let store = window.global::<BrowserImportStore>();
            store.set_open(false);
            reset(&store);
            PLAN.with(|slot| slot.borrow_mut().take());
        }
    });
}

/// Asks for the preview and comes back through the event loop.
///
/// The work leaves the interface thread; the answer has to come back to it,
/// because Slint globals can only be touched from there.
fn read_file(window: &AppWindow, backend: &Arc<Backend>, path: PathBuf) {
    window.global::<BrowserImportStore>().set_busy(true);

    let deliver = window.as_weak();
    let shown = path.display().to_string();
    backend.browser_csv_plan_async(path, move |outcome| {
        let _ = deliver.upgrade_in_event_loop(move |window| {
            let store = window.global::<BrowserImportStore>();
            store.set_busy(false);

            match outcome {
                Ok(plan) => {
                    let rows: Vec<ImportedLoginRow> = plan
                        .rows
                        .iter()
                        .map(|row| ImportedLoginRow {
                            title: row.title.as_str().into(),
                            site: row.site.as_str().into(),
                            username: row.username.as_str().into(),
                            repeated: row.repeated,
                        })
                        .collect();

                    store.set_summary(preview_of(plan.rows.len(), plan.fresh()).into());
                    store.set_rows(ModelRc::new(VecModel::from(rows)));
                    store.set_file_path(shown.into());
                    store.set_file_removed(false);
                    store.set_step(ImportStep::Preview);
                    store.set_error(SharedString::new());
                    PLAN.with(|slot| *slot.borrow_mut() = Some(plan));
                }
                Err(error) => store.set_error(format!("{error}").into()),
            }
        });
    });
}

/// System dialog. Modal on purpose: it is the user choosing.
fn pick_csv() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(lang::tr("Choose the exported file"))
        .add_filter(lang::tr("Password CSV"), &["csv"])
        .pick_file()
}

fn preview_of(total: usize, fresh: usize) -> String {
    let repeated = total.saturating_sub(fresh);
    match (fresh, repeated) {
        (0, 0) => lang::tr("The file brought no passwords."),
        (0, _) => lang::tr_n(
            "The {n} password in the file is already in the vault.",
            "All {n} passwords in the file are already in the vault.",
            repeated as i64,
        ),
        (_, 0) => lang::tr_n(
            "{n} password to save.",
            "{n} passwords to save.",
            fresh as i64,
        ),
        _ => lang::tr_args(
            "{} passwords to save; {} are already in the vault and are left out.",
            &[&fresh, &repeated],
        ),
    }
}

fn summary_of(outcome: &ImportOutcome) -> String {
    let saved = match outcome.added {
        0 => lang::tr("Nothing was saved."),
        count => lang::tr_n(
            "{n} password saved in the vault.",
            "{n} passwords saved in the vault.",
            count as i64,
        ),
    };
    // The refusal is told, not swallowed: a line with an address the vault does not
    // accept disappears in silence if nobody says so.
    match outcome.refused {
        0 => saved,
        count => format!(
            "{saved} {}",
            lang::tr_n(
                "{n} line was refused because of an invalid address.",
                "{n} lines were refused because of an invalid address.",
                count as i64,
            )
        ),
    }
}

fn reset(store: &BrowserImportStore) {
    store.set_step(ImportStep::Browser);
    store.set_rows(ModelRc::new(VecModel::<ImportedLoginRow>::default()));
    store.set_steps(ModelRc::new(VecModel::<SharedString>::default()));
    store.set_summary(SharedString::new());
    store.set_error(SharedString::new());
    store.set_file_path(SharedString::new());
    store.set_file_removed(false);
    store.set_busy(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_counts_what_stays_out() {
        assert!(preview_of(0, 0).contains("no passwords"));
        assert!(preview_of(3, 0).contains("All 3 passwords in the file"));
        assert!(preview_of(3, 3).contains("3 passwords to save"));
        let mixed = preview_of(5, 2);
        assert!(mixed.contains("2 passwords"), "{mixed}");
        assert!(mixed.contains("3 are already"), "{mixed}");
    }

    #[test]
    fn the_summary_counts_one_and_many() {
        let one = ImportOutcome {
            added: 1,
            refused: 0,
        };
        assert!(summary_of(&one).contains("1 password saved"));
        let many = ImportOutcome {
            added: 4,
            refused: 0,
        };
        assert!(summary_of(&many).starts_with("4 passwords"));
        let none = ImportOutcome {
            added: 0,
            refused: 0,
        };
        assert!(summary_of(&none).contains("Nothing"));
        let mixed = ImportOutcome {
            added: 2,
            refused: 3,
        };
        assert!(
            summary_of(&mixed).contains("3 lines"),
            "counts the refused ones"
        );
    }
}
