//! Fluxo dos logins de site: listar, criar, editar e excluir.
//!
//! A lista não carrega senha. Ela só sai do cofre para o formulário de edição.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, SiteLoginDraft, SiteLoginRow, SiteLoginStore};
use crate::backend::Backend;
use crate::libs::models::{SiteLogin, SiteLoginSummary, SiteMatch, SiteUri};

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<SiteLoginStore>();

    let handle = window.as_weak();
    store.on_create_requested(move || {
        if let Some(window) = handle.upgrade() {
            open_form(&window, SiteLoginDraft::default());
        }
    });

    let handle = window.as_weak();
    let editing = Arc::clone(&backend);
    store.on_edit_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            match editing.site_login(&id) {
                Ok(login) => open_form(&window, to_draft(&login)),
                Err(error) => show_error(&window, &error),
            }
        }
    });

    let handle = window.as_weak();
    let deleting = Arc::clone(&backend);
    store.on_delete_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            match deleting.site_login_delete(&id) {
                Ok(()) => refresh(&window, &deleting),
                Err(error) => show_error(&window, &error),
            }
        }
    });

    let handle = window.as_weak();
    store.on_form_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            close_form(&window);
        }
    });

    let generating = Arc::clone(&backend);
    store.on_generate_password(move || generating.generate_password().expose().into());

    let handle = window.as_weak();
    store.on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let saved = from_draft(&backend, &draft).and_then(|login| backend.site_login_save(login));
        match saved {
            Ok(_) => {
                close_form(&window);
                refresh(&window, &backend);
            }
            Err(error) => show_error(&window, &error),
        }
    });
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    let store = window.global::<SiteLoginStore>();
    match backend.site_logins() {
        Ok(logins) => {
            let rows: Vec<SiteLoginRow> = logins.iter().map(to_row).collect();
            store.set_rows(ModelRc::new(VecModel::from(rows)));
            store.set_error(SharedString::new());
        }
        Err(error) => show_error(window, &error),
    }
}

fn show_error(window: &AppWindow, error: &anyhow::Error) {
    window
        .global::<SiteLoginStore>()
        .set_error(format!("{error}").into());
}

fn open_form(window: &AppWindow, draft: SiteLoginDraft) {
    let store = window.global::<SiteLoginStore>();
    store.set_draft(draft);
    store.set_error(SharedString::new());
    store.set_form_open(true);
}

fn close_form(window: &AppWindow) {
    let store = window.global::<SiteLoginStore>();
    store.set_form_open(false);
    store.set_draft(SiteLoginDraft::default());
    store.set_error(SharedString::new());
}

/// `https://` é o normal e só ocupa espaço; `http://` continua à vista.
fn join_sites(uris: &[SiteUri], separator: &str) -> SharedString {
    let sites: Vec<&str> = uris
        .iter()
        .map(|item| item.uri.strip_prefix("https://").unwrap_or(&item.uri))
        .collect();
    sites.join(separator).into()
}

fn to_row(login: &SiteLoginSummary) -> SiteLoginRow {
    SiteLoginRow {
        id: login.id.as_str().into(),
        title: login.title.as_str().into(),
        username: login.username.as_str().into(),
        sites: join_sites(&login.uris, ", "),
    }
}

fn to_draft(login: &SiteLogin) -> SiteLoginDraft {
    let exact = |item: &SiteUri| item.matching == SiteMatch::Host;
    SiteLoginDraft {
        id: login.id.as_str().into(),
        title: login.title.as_str().into(),
        username: login.username.as_str().into(),
        password: login.password.expose().into(),
        totp: login.totp.expose().into(),
        notes: login.notes.expose().into(),
        sites: join_sites(&login.uris, "\n"),
        exact: !login.uris.is_empty() && login.uris.iter().all(exact),
    }
}

/// Parte do que está no cofre, para não perder os campos que não têm tela.
fn from_draft(backend: &Backend, draft: &SiteLoginDraft) -> anyhow::Result<SiteLogin> {
    let mut login = if draft.id.is_empty() {
        SiteLogin::default()
    } else {
        backend.site_login(&draft.id)?
    };
    let matching = if draft.exact {
        SiteMatch::Host
    } else {
        SiteMatch::BaseDomain
    };
    login.title = draft.title.to_string();
    login.username = draft.username.to_string();
    login.password = draft.password.as_str().into();
    login.totp = draft.totp.trim().into();
    login.notes = draft.notes.as_str().into();
    login.uris = draft
        .sites
        .split_whitespace()
        .map(|uri| SiteUri {
            uri: uri.to_string(),
            matching,
        })
        .collect();
    Ok(login)
}
