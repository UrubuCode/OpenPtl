//! Importing from another program, today Termius: reading and writing run outside the event loop.

use std::sync::Arc;

use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{connections_flow, keychain_flow, known_hosts_flow};
use super::{AppWindow, TermiusRow, TermiusStep, TermiusStore};
use crate::backend::{Backend, TermiusSummary};
use crate::lang;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<TermiusStore>();

    let handle = window.as_weak();
    let looking = Arc::clone(&backend);
    store.on_open_requested(move || {
        if let Some(window) = handle.upgrade() {
            reset(&window);
            let store = window.global::<TermiusStore>();
            store.set_available(looking.termius_available());
            store.set_open(true);
        }
    });

    let handle = window.as_weak();
    store.on_termius_chosen(move || {
        if let Some(window) = handle.upgrade() {
            let store = window.global::<TermiusStore>();
            store.set_step(TermiusStep::Intro);
        }
    });

    let handle = window.as_weak();
    store.on_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            // In the middle of a write, closing would hide the result.
            if !window.global::<TermiusStore>().get_busy() {
                reset(&window);
            }
        }
    });

    let handle = window.as_weak();
    let reading = Arc::clone(&backend);
    store.on_read_requested(move || {
        if let Some(window) = begin(&handle) {
            let handle = window.as_weak();
            reading.termius_preview(move |outcome| {
                let _ = handle.upgrade_in_event_loop(move |window| {
                    show(&window, outcome, TermiusStep::Preview);
                });
            });
        }
    });

    let handle = window.as_weak();
    store.on_import_requested(move || {
        if let Some(window) = begin(&handle) {
            let handle = window.as_weak();
            let facade = Arc::clone(&backend);
            backend.termius_import(move |outcome| {
                let _ = handle.upgrade_in_event_loop(move |window| {
                    show(&window, outcome, TermiusStep::Done);
                    connections_flow::refresh(&window, &facade);
                    keychain_flow::refresh(&window, &facade);
                    known_hosts_flow::refresh(&window, &facade);
                });
            });
        }
    });
}

/// One request at a time.
fn begin(handle: &slint::Weak<AppWindow>) -> Option<AppWindow> {
    let window = handle.upgrade()?;
    let store = window.global::<TermiusStore>();
    if store.get_busy() {
        return None;
    }
    store.set_busy(true);
    store.set_error(SharedString::new());
    drop(store);
    Some(window)
}

fn reset(window: &AppWindow) {
    let store = window.global::<TermiusStore>();
    store.set_open(false);
    store.set_step(TermiusStep::Source);
    store.set_rows(ModelRc::default());
    store.set_error(SharedString::new());
}

fn show(window: &AppWindow, outcome: Result<TermiusSummary>, step: TermiusStep) {
    let store = window.global::<TermiusStore>();
    store.set_busy(false);
    let summary = match outcome {
        Ok(summary) => summary,
        Err(error) => {
            store.set_error(error.to_string().into());
            return;
        }
    };
    store.set_step(step);
    store.set_summary(headline(&summary, step).into());
    store.set_notes(notes(&summary).into());
    store.set_nothing_new(summary.nothing_new());
    let rows: Vec<TermiusRow> = summary
        .hosts
        .iter()
        .map(|host| TermiusRow {
            name: host.name.as_str().into(),
            address: host.address.as_str().into(),
            // The plan carries an identifier; what the row shows is the
            // sentence for it, translated here.
            credential: match host.credential {
                "ssh_key" => lang::tr("SSH key"),
                "password" => lang::tr("password"),
                _ => lang::tr("no credential"),
            }
            .into(),
            repeated: host.repeated,
        })
        .collect();
    store.set_rows(ModelRc::new(VecModel::from(rows)));
}

fn count(total: usize, one: &str, many: &str) -> String {
    lang::tr_n(one, many, total as i64)
}

fn headline(summary: &TermiusSummary, step: TermiusStep) -> String {
    let parts = [
        (summary.new_hosts, "{n} server", "{n} servers"),
        (summary.new_keys, "{n} SSH key", "{n} SSH keys"),
        (
            summary.new_trusted,
            "{n} trusted server",
            "{n} trusted servers",
        ),
    ];
    let parts = parts.into_iter().filter(|(total, ..)| *total > 0);
    let parts: Vec<_> = parts
        .map(|(total, one, many)| count(total, one, many))
        .collect();
    let done = matches!(step, TermiusStep::Done);
    match parts.as_slice() {
        [] if summary.completed > 0 => match step {
            TermiusStep::Done => lang::tr("Credentials completed"),
            _ => lang::tr("Only credentials left to complete"),
        },
        [] if summary.organized > 0 => match step {
            TermiusStep::Done => lang::tr("Folders organized"),
            _ => lang::tr("Only folders left to organize"),
        },
        [] => lang::tr("Nothing new: what is in Termius is already in this vault."),
        [only] if done => lang::tr_args("Imported: {}", &[only]),
        [only] => lang::tr_args("Importing: {}", &[only]),
        [first @ .., last] if done => {
            lang::tr_args("Imported: {} and {}", &[&first.join(", "), last])
        }
        [first @ .., last] => lang::tr_args("Importing: {} and {}", &[&first.join(", "), last]),
    }
}

fn notes(summary: &TermiusSummary) -> String {
    let repeated = summary.hosts.iter().filter(|host| host.repeated).count();
    let repeated = repeated.saturating_sub(summary.organized + summary.completed);
    let bare = summary.hosts.iter().filter(|host| !host.repeated);
    let bare = bare.filter(|host| host.credential == "none").count();
    let lines = [
        (
            summary.completed,
            "{n} is already in the vault without a credential and gets the one from Termius.",
            "{n} are already in the vault without a credential and get the ones from Termius.",
        ),
        (
            summary.organized,
            "{n} is already in the vault and moves to its folder.",
            "{n} are already in the vault and move to their folders.",
        ),
        (
            repeated,
            "{n} is already in the vault and stays as it is.",
            "{n} are already in the vault and stay as they are.",
        ),
        (
            bare,
            "{n} has no password or key in Termius: complete it later.",
            "{n} have no password or key in Termius: complete them later.",
        ),
        (
            summary.dropped_passwords,
            "{n} had a key and a password: the key came over.",
            "{n} had keys and passwords: the keys came over.",
        ),
        (
            summary.conflicts,
            "{n} trusted server has another identity in this vault and was not replaced.",
            "{n} trusted servers have another identity in this vault and were not replaced.",
        ),
        (
            summary.unreadable,
            "{n} record could not be read.",
            "{n} records could not be read.",
        ),
    ];
    let lines = lines.into_iter().filter(|(total, ..)| *total > 0);
    let lines: Vec<_> = lines
        .map(|(total, one, many)| count(total, one, many))
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_reads_like_a_sentence() {
        let mut summary = TermiusSummary {
            hosts: Vec::new(),
            new_hosts: 22,
            new_keys: 1,
            new_trusted: 48,
            conflicts: 1,
            unreadable: 0,
            dropped_passwords: 2,
            organized: 0,
            completed: 0,
        };
        assert_eq!(
            headline(&summary, TermiusStep::Preview),
            "Importing: 22 servers, 1 SSH key and 48 trusted servers"
        );
        assert_eq!(notes(&summary).lines().count(), 2);
        (summary.new_hosts, summary.new_trusted) = (0, 0);
        assert_eq!(headline(&summary, TermiusStep::Done), "Imported: 1 SSH key");
        summary.new_keys = 0;
        assert!(headline(&summary, TermiusStep::Preview).starts_with("Nothing new"));
    }
}
