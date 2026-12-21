//! Importing from MobaXterm: pick a file, review, save.
//!
//! Reading and writing run outside the event loop. The preview that was shown
//! stays here, and saving only goes ahead if reading again gives the same.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::connections_flow;
use super::{AppWindow, MobaxtermRow, MobaxtermSkipRow, MobaxtermStep, MobaxtermStore};
use crate::backend::{Backend, MobaxtermSummary};
use crate::lang;
use crate::libs::mobaxterm::Skip;

thread_local! {
    /// The file and the summary the person is looking at.
    static SHOWN: RefCell<Option<(PathBuf, MobaxtermSummary)>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<MobaxtermStore>();
    store.set_supported(backend.mobaxterm_supported());

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_open_requested(move || {
        if let Some(window) = handle.upgrade() {
            reset(&window);
            let store = window.global::<MobaxtermStore>();
            store.set_installed_found(facade.mobaxterm_installed_file().is_some());
            store.set_open(true);
        }
    });

    let handle = window.as_weak();
    store.on_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            // In the middle of a write, closing would hide the result.
            if !window.global::<MobaxtermStore>().get_busy() {
                reset(&window);
            }
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_installed_chosen(move || {
        if let Some(path) = facade.mobaxterm_installed_file() {
            read(&handle, &facade, path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_file_chosen(move || {
        if let Some(path) = pick_file() {
            read(&handle, &facade, path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_import_requested(move || {
        let Some((path, shown)) = SHOWN.with(|slot| slot.borrow().clone()) else {
            return;
        };
        if let Some(window) = begin(&handle) {
            let handle = window.as_weak();
            let refresh = Arc::clone(&facade);
            facade.mobaxterm_import(path, shown, move |outcome| {
                let _ = handle.upgrade_in_event_loop(move |window| {
                    SHOWN.with(|slot| *slot.borrow_mut() = None);
                    show(&window, outcome, MobaxtermStep::Done, None);
                    connections_flow::refresh(&window, &refresh);
                });
            });
        }
    });
}

fn read(handle: &slint::Weak<AppWindow>, backend: &Backend, path: PathBuf) {
    if let Some(window) = begin(handle) {
        let handle = window.as_weak();
        let shown = path.clone();
        backend.mobaxterm_preview(path, move |outcome| {
            let _ = handle.upgrade_in_event_loop(move |window| {
                if let Ok(summary) = &outcome {
                    SHOWN.with(|slot| *slot.borrow_mut() = Some((shown.clone(), summary.clone())));
                }
                show(&window, outcome, MobaxtermStep::Preview, Some(&shown));
            });
        });
    }
}

/// System dialog. Modal on purpose: it is the user choosing. The portable
/// edition keeps its ini next to the executable, so any folder may hold it.
fn pick_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(lang::tr("Choose the MobaXterm file"))
        .add_filter(
            lang::tr("MobaXterm sessions"),
            &["ini", "mxtsessions", "moba"],
        )
        .pick_file()
}

/// One request at a time.
fn begin(handle: &slint::Weak<AppWindow>) -> Option<AppWindow> {
    let window = handle.upgrade()?;
    let store = window.global::<MobaxtermStore>();
    if store.get_busy() {
        return None;
    }
    store.set_busy(true);
    store.set_error(SharedString::new());
    drop(store);
    Some(window)
}

fn reset(window: &AppWindow) {
    SHOWN.with(|slot| *slot.borrow_mut() = None);
    let store = window.global::<MobaxtermStore>();
    store.set_open(false);
    store.set_step(MobaxtermStep::Pick);
    store.set_rows(ModelRc::default());
    store.set_skipped(ModelRc::default());
    store.set_error(SharedString::new());
    store.set_file_path(SharedString::new());
}

fn show(
    window: &AppWindow,
    outcome: Result<MobaxtermSummary>,
    step: MobaxtermStep,
    path: Option<&PathBuf>,
) {
    let store = window.global::<MobaxtermStore>();
    store.set_busy(false);
    let summary = match outcome {
        Ok(summary) => summary,
        Err(error) => {
            store.set_error(error.to_string().into());
            return;
        }
    };
    if let Some(path) = path {
        store.set_file_path(path.display().to_string().into());
    }
    store.set_step(step);
    store.set_summary(headline(&summary, step).into());
    store.set_notes(notes(&summary).into());
    store.set_nothing_new(summary.nothing_new());
    let rows: Vec<MobaxtermRow> = summary
        .sessions
        .iter()
        .map(|item| MobaxtermRow {
            name: item.name.as_str().into(),
            address: address(&item.user, &item.host, item.port).into(),
            note: row_note(item.routed, item.sftp_only, item.user.is_empty()).into(),
            repeated: item.repeated,
        })
        .collect();
    store.set_rows(ModelRc::new(VecModel::from(rows)));
    let skipped: Vec<MobaxtermSkipRow> = summary
        .skipped
        .iter()
        .map(|item| MobaxtermSkipRow {
            name: item.name.as_str().into(),
            reason: reason(&item.reason).into(),
        })
        .collect();
    store.set_skipped(ModelRc::new(VecModel::from(skipped)));
}

fn address(user: &str, host: &str, port: u16) -> String {
    if user.is_empty() {
        format!("{host}:{port}")
    } else {
        format!("{user}@{host}:{port}")
    }
}

fn row_note(routed: bool, sftp_only: bool, no_user: bool) -> String {
    let mut parts = Vec::new();
    if no_user {
        parts.push(lang::tr("no user"));
    }
    if routed {
        parts.push(lang::tr("gateway not imported"));
    }
    if sftp_only {
        parts.push(lang::tr("SFTP only"));
    }
    parts.join(", ")
}

/// The reader names a reason; this is the sentence for it.
fn reason(skip: &Skip) -> String {
    match skip {
        Skip::UnsupportedType(_) => lang::tr("Only SSH and SFTP sessions are imported."),
        Skip::Malformed => lang::tr("The line does not look like a session."),
        Skip::MissingHost => lang::tr("The session has no address."),
        Skip::InvalidPort => lang::tr("The port is not a valid number."),
    }
}

fn headline(summary: &MobaxtermSummary, step: MobaxtermStep) -> String {
    let done = matches!(step, MobaxtermStep::Done);
    if summary.nothing_new() {
        return lang::tr("Nothing new: what is in this file is already in this vault.");
    }
    let line = if done {
        "{} of {} sessions imported"
    } else {
        "{} of {} sessions will be imported"
    };
    lang::tr_args(line, &[&summary.new_connections, &summary.total])
}

fn notes(summary: &MobaxtermSummary) -> String {
    let lines = [
        (
            summary.repeated(),
            "{n} is already in the vault and stays as it is.",
            "{n} are already in the vault and stay as they are.",
        ),
        (
            summary.skipped.len(),
            "{n} line was not imported: see the reason below.",
            "{n} lines were not imported: see the reasons below.",
        ),
        (
            summary.new_folders,
            "{n} new folder will be created.",
            "{n} new folders will be created.",
        ),
    ];
    let mut lines: Vec<_> = lines
        .into_iter()
        .filter(|(total, ..)| *total > 0)
        .map(|(total, one, many)| lang::tr_n(one, many, total as i64))
        .collect();
    lines.push(lang::tr("Passwords were not read: enter them again here."));
    lines.join("\n")
}
