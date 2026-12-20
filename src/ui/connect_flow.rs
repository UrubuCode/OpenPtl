//! The stages of a connection that has not opened yet, and what to do when it stops.

use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{AppWindow, ConnectLine, ConnectProgress, ConnectionStore, SessionStore};
use crate::backend::{Backend, ConnectView};
use crate::lang;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<SessionStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_retry_requested(move |id| {
        facade.session_retry(&id);
        if let Some(window) = handle.upgrade() {
            publish(&window, &facade);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_edit_requested(move |id| {
        let profile = facade.session_profile(&id);
        if let (Some(window), Some(profile)) = (handle.upgrade(), profile) {
            let connections = window.global::<ConnectionStore>();
            connections.invoke_edit_requested(profile.into());
        }
    });

    store.on_log_copied(move |id| copy_log(&backend, &id));
}

pub(super) fn copy_log(backend: &Backend, id: &str) {
    let views = backend.connecting();
    if let Some(view) = views.iter().find(|view| view.session == id) {
        super::clipboard::copy(&view.log());
    }
}

pub(super) fn publish(window: &AppWindow, backend: &Backend) {
    let store = window.global::<SessionStore>();
    let views = backend.connecting();
    // Arrives on every output of any terminal, almost always with nothing to show.
    if views.is_empty() && store.get_connecting().row_count() == 0 {
        return;
    }
    let rows: Vec<_> = views.iter().map(to_progress).collect();
    store.set_connecting(ModelRc::new(VecModel::from(rows)));
}

pub(super) fn to_progress(view: &ConnectView) -> ConnectProgress {
    let lines = view.steps.iter().map(|step| ConnectLine {
        time: step.time.as_str().into(),
        text: step.text.as_str().into(),
    });
    ConnectProgress {
        session: view.session.as_str().into(),
        label: view.label.as_str().into(),
        stage: view.stage as i32,
        failure: view.failure.clone().unwrap_or_default().into(),
        // `hint` is a `const` sentence in the domain, so the English IS the
        // catalogue key and the translation happens here, where it is drawn.
        hint: lang::tr(view.hint()).into(),
        waiting: view.waiting,
        lines: ModelRc::new(VecModel::from_iter(lines)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::ssh::progress::{Progress, Stage};

    #[test]
    fn the_screen_says_where_it_stopped_and_the_copy_carries_the_reason() {
        let mut progress = Progress::default();
        progress.add(Stage::Credential, "Lendo".into());
        progress.add(Stage::Enter, "Entrando".into());
        let mut view = ConnectView {
            session: "a".into(),
            label: "maria@loja".into(),
            stage: progress.stage,
            steps: progress.steps,
            failure: None,
            waiting: false,
        };
        assert!(to_progress(&view).hint.is_empty());
        view.failure = Some("Servidor recusou".into());
        let row = to_progress(&view);
        assert_eq!((row.stage, row.lines.row_count()), (3, 2));
        assert!(row.hint.contains("password"));
        let log = view.log();
        assert!(log.starts_with("maria@loja\n") && log.ends_with("Servidor recusou"));
    }
}
