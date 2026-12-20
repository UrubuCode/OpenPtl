//! Site logins flow: list, create, edit and delete.
//!
//! The list carries no password. It leaves the vault only for the edit form.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::connections_flow::grid_rows;
use super::{
    AppWindow, OldPasswordRow, SiteLoginDraft, SiteLoginGridRow, SiteLoginRow, SiteLoginStore,
};
use crate::backend::Backend;
use crate::lang;
use crate::libs::models::{Passkey, SiteLogin, SiteLoginSummary, SiteUri};
use crate::libs::vault::{replace_sites, sites_are_exact, OldPassword, TrashedLogin};

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<SiteLoginStore>();

    let handle = window.as_weak();
    let clearing = Arc::clone(&backend);
    store.on_clear_confirmed(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<SiteLoginStore>();
        match clearing.site_logins_clear() {
            Ok(_) => {
                store.set_clear_open(false);
                store.set_clear_error(SharedString::new());
                // The open domain and the password on display pointed at what
                // just vanished.
                super::login_groups::forget();
                refresh(&window, &clearing);
            }
            Err(error) => store.set_clear_error(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    store.on_create_requested(move || {
        if let Some(window) = handle.upgrade() {
            open_form(&window, SiteLoginDraft::default(), Vec::new());
        }
    });

    let handle = window.as_weak();
    let editing = Arc::clone(&backend);
    store.on_edit_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            let opened = editing
                .site_login(&id)
                .and_then(|login| Ok((login, editing.site_login_history(&id)?)));
            match opened {
                Ok((login, history)) => open_form(&window, to_draft(&login), history),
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

    let handle = window.as_weak();
    let restoring = Arc::clone(&backend);
    store.on_restore_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            match restoring.site_trash_restore(&id) {
                Ok(()) => refresh(&window, &restoring),
                Err(error) => show_error(&window, &error),
            }
        }
    });

    let handle = window.as_weak();
    let erasing = Arc::clone(&backend);
    store.on_erase_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            let chosen = (!id.is_empty()).then_some(id.as_str());
            match erasing.site_trash_delete(chosen) {
                Ok(()) => refresh(&window, &erasing),
                Err(error) => show_error(&window, &error),
            }
        }
    });

    let handle = window.as_weak();
    let dropping = Arc::clone(&backend);
    store.on_passkey_delete_requested(move |id| {
        if let Some(window) = handle.upgrade() {
            match dropping.passkey_delete(&id) {
                Ok(()) => refresh(&window, &dropping),
                Err(error) => show_error(&window, &error),
            }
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
    let read = backend
        .site_logins()
        .and_then(|logins| Ok((logins, backend.site_trash()?, backend.passkeys()?)));
    match read {
        Ok((logins, trash, passkeys)) => {
            let rows: Vec<SiteLoginRow> = passkeys.iter().map(to_passkey_row).collect();
            store.set_passkeys(ModelRc::new(VecModel::from(rows)));
            let trashed: Vec<SiteLoginRow> = trash.iter().map(to_trash_row).collect();
            store.set_trash(ModelRc::new(VecModel::from(trashed)));
            let rows: Vec<SiteLoginRow> = logins.iter().map(to_row).collect();
            let grid = grid_rows(rows.clone(), |cells| SiteLoginGridRow { cells });
            store.set_grid(ModelRc::new(VecModel::from(grid)));
            store.set_total(rows.len() as i32);
            store.set_rows(ModelRc::new(VecModel::from(rows)));
            store.set_error(SharedString::new());
            super::login_groups::publish(window, backend);
        }
        Err(error) => show_error(window, &error),
    }
}

fn show_error(window: &AppWindow, error: &anyhow::Error) {
    window
        .global::<SiteLoginStore>()
        .set_error(format!("{error}").into());
}

fn open_form(window: &AppWindow, draft: SiteLoginDraft, history: Vec<OldPassword>) {
    let store = window.global::<SiteLoginStore>();
    let rows: Vec<OldPasswordRow> = history
        .iter()
        .map(|item| OldPasswordRow {
            changed_at: date(item.changed_at),
            password: item.password.expose().into(),
        })
        .collect();
    store.set_history(ModelRc::new(VecModel::from(rows)));
    store.set_draft(draft);
    store.set_error(SharedString::new());
    store.set_form_open(true);
}

fn close_form(window: &AppWindow) {
    let store = window.global::<SiteLoginStore>();
    store.set_form_open(false);
    store.set_history(ModelRc::default());
    store.set_draft(SiteLoginDraft::default());
    store.set_error(SharedString::new());
}

/// `https://` is the norm and only takes up space; `http://` stays visible.
fn join_sites(uris: &[SiteUri], separator: &str) -> SharedString {
    let sites: Vec<&str> = uris
        .iter()
        .map(|item| item.uri.strip_prefix("https://").unwrap_or(&item.uri))
        .collect();
    sites.join(separator).into()
}

fn date(seconds: i64) -> SharedString {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|at| at.with_timezone(&chrono::Local).format("%d/%m/%Y"))
        .map(|text| text.to_string().into())
        .unwrap_or_default()
}

fn to_trash_row(item: &TrashedLogin) -> SiteLoginRow {
    SiteLoginRow {
        id: item.login.id.as_str().into(),
        title: item.login.title.as_str().into(),
        username: item.login.username.as_str().into(),
        sites: lang::tr_args("deleted on {}", &[&date(item.deleted_at)]).into(),
    }
}

fn to_passkey_row(item: &Passkey) -> SiteLoginRow {
    let name = match item.rp_name.trim() {
        "" => &item.rp_id,
        name => name,
    };
    SiteLoginRow {
        id: item.id.as_str().into(),
        title: name.into(),
        username: item.username.as_str().into(),
        sites: lang::tr_args("{}, created on {}", &[&item.rp_id, &date(item.created_at)]).into(),
    }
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
    SiteLoginDraft {
        id: login.id.as_str().into(),
        title: login.title.as_str().into(),
        username: login.username.as_str().into(),
        password: login.password.expose().into(),
        totp: login.totp.expose().into(),
        notes: login.notes.expose().into(),
        sites: join_sites(&login.uris, "\n"),
        exact: sites_are_exact(&login.uris),
    }
}

/// Starts from what is in the vault, so the fields that have no screen are not lost.
fn from_draft(backend: &Backend, draft: &SiteLoginDraft) -> anyhow::Result<SiteLogin> {
    let mut login = if draft.id.is_empty() {
        SiteLogin::default()
    } else {
        backend.site_login(&draft.id)?
    };
    login.title = draft.title.to_string();
    login.username = draft.username.to_string();
    login.password = draft.password.as_str().into();
    login.totp = draft.totp.trim().into();
    login.notes = draft.notes.as_str().into();
    let typed = draft.sites.split_whitespace().map(str::to_string);
    replace_sites(&mut login, typed.collect(), draft.exact);
    Ok(login)
}
