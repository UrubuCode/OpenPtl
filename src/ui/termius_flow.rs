//! Importar de outro programa, hoje o Termius: a leitura e a gravação rodam fora do laço de eventos.

use std::sync::Arc;

use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{connections_flow, keychain_flow, known_hosts_flow};
use super::{AppWindow, TermiusRow, TermiusStep, TermiusStore};
use crate::backend::{Backend, TermiusSummary};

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
            // No meio de uma gravação, fechar esconderia o resultado.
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

/// Um pedido por vez.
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
            credential: host.credential.into(),
            repeated: host.repeated,
        })
        .collect();
    store.set_rows(ModelRc::new(VecModel::from(rows)));
}

fn count(total: usize, one: &str, many: &str) -> String {
    format!("{total} {}", if total == 1 { one } else { many })
}

fn headline(summary: &TermiusSummary, step: TermiusStep) -> String {
    let parts = [
        (summary.new_hosts, "servidor", "servidores"),
        (summary.new_keys, "chave SSH", "chaves SSH"),
        (
            summary.new_trusted,
            "servidor confiável",
            "servidores confiáveis",
        ),
    ];
    let parts = parts.into_iter().filter(|(total, ..)| *total > 0);
    let parts: Vec<_> = parts
        .map(|(total, one, many)| count(total, one, many))
        .collect();
    let verb = match step {
        TermiusStep::Done => "Importado",
        _ => "A importar",
    };
    match parts.as_slice() {
        [] if summary.completed > 0 => match step {
            TermiusStep::Done => "Credenciais completadas".into(),
            _ => "Só falta completar credenciais".into(),
        },
        [] if summary.organized > 0 => match step {
            TermiusStep::Done => "Pastas organizadas".into(),
            _ => "Só falta organizar as pastas".into(),
        },
        [] => "Nada novo: o que está no Termius já está neste cofre.".into(),
        [only] => format!("{verb}: {only}"),
        [first @ .., last] => format!("{verb}: {} e {last}", first.join(", ")),
    }
}

fn notes(summary: &TermiusSummary) -> String {
    let repeated = summary.hosts.iter().filter(|host| host.repeated).count();
    let repeated = repeated.saturating_sub(summary.organized + summary.completed);
    let bare = summary.hosts.iter().filter(|host| !host.repeated);
    let bare = bare
        .filter(|host| host.credential == "sem credencial")
        .count();
    let lines = [
        (
            summary.completed,
            "já está no cofre sem credencial e recebe a do Termius.",
            "já estão no cofre sem credencial e recebem a do Termius.",
        ),
        (
            summary.organized,
            "já está no cofre e vai para a pasta dela.",
            "já estão no cofre e vão para as pastas delas.",
        ),
        (
            repeated,
            "já está no cofre e fica como está.",
            "já estão no cofre e ficam como estão.",
        ),
        (
            bare,
            "não tem senha nem chave no Termius: complete depois.",
            "não têm senha nem chave no Termius: complete depois.",
        ),
        (
            summary.dropped_passwords,
            "tinha chave e senha: veio a chave.",
            "tinham chave e senha: veio a chave.",
        ),
        (
            summary.conflicts,
            "servidor confiável tem outra identidade neste cofre e não foi trocado.",
            "servidores confiáveis têm outra identidade neste cofre e não foram trocados.",
        ),
        (
            summary.unreadable,
            "registro não pôde ser lido.",
            "registros não puderam ser lidos.",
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
            "A importar: 22 servidores, 1 chave SSH e 48 servidores confiáveis"
        );
        assert_eq!(notes(&summary).lines().count(), 2);
        (summary.new_hosts, summary.new_trusted) = (0, 0);
        assert_eq!(
            headline(&summary, TermiusStep::Done),
            "Importado: 1 chave SSH"
        );
        summary.new_keys = 0;
        assert!(headline(&summary, TermiusStep::Preview).starts_with("Nada novo"));
    }
}
