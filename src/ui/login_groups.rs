//! The login list grouped by domain.
//!
//! Separate from `site_logins_flow.rs` because that file already handles the
//! form, the trash and the passkeys, and because grouping has state of its
//! own: which domain is open and which password is on show.
//!
//! What this screen saves is not decryption — `site_logins.bin` is a single
//! file, and opening it costs one. It is **drawing**: a thousand passwords
//! were a thousand cards built at once, and that is what froze on entering
//! the page. Grouped by domain, there are dozens.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, LoginAccountRow, LoginGroupRow, SiteLoginStore};
use crate::backend::Backend;
use crate::libs::domains::{self, Entry};

thread_local! {
    /// The open domain, and the account whose password is on show.
    ///
    /// Presentation state, so it lives here and not in the vault. The
    /// password itself is never kept: it is fetched when the eye opens and
    /// leaves the model when it closes.
    static OPEN: RefCell<String> = const { RefCell::new(String::new()) };
    static SHOWN: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<SiteLoginStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_query_changed(move |text| {
        if let Some(window) = handle.upgrade() {
            window.global::<SiteLoginStore>().set_query(text);
            // Searching closes what was open: the open group may not even exist
            // in the new result.
            OPEN.with(|slot| slot.borrow_mut().clear());
            SHOWN.with(|slot| slot.borrow_mut().clear());
            publish(&window, &facade);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_group_toggled(move |domain| {
        if let Some(window) = handle.upgrade() {
            OPEN.with(|slot| {
                let mut open = slot.borrow_mut();
                // Clicking on what is already open closes it.
                *open = if *open == domain.as_str() {
                    String::new()
                } else {
                    domain.to_string()
                };
            });
            SHOWN.with(|slot| slot.borrow_mut().clear());
            publish(&window, &facade);
        }
    });

    let handle = window.as_weak();
    store.on_reveal_toggled(move |id| {
        if let Some(window) = handle.upgrade() {
            SHOWN.with(|slot| {
                let mut shown = slot.borrow_mut();
                *shown = if *shown == id.as_str() {
                    String::new()
                } else {
                    id.to_string()
                };
            });
            publish(&window, &backend);
        }
    });
}

/// Builds the grouped list and the accounts of the open group.
pub fn publish(window: &AppWindow, backend: &Backend) {
    let store = window.global::<SiteLoginStore>();
    let Ok(summaries) = backend.site_logins() else {
        return;
    };

    let entries: Vec<Entry> = summaries
        .iter()
        .map(|login| Entry {
            id: login.id.clone(),
            title: login.title.clone(),
            username: login.username.clone(),
            host: login
                .uris
                .first()
                .map(|uri| domains::host_of(&uri.uri))
                .unwrap_or_default(),
        })
        .collect();

    let query = store.get_query().to_string();
    let groups = domains::group(entries, &query);
    let open = OPEN.with(|slot| slot.borrow().clone());

    let rows: Vec<LoginGroupRow> = groups
        .iter()
        .map(|group| LoginGroupRow {
            domain: group.domain.as_str().into(),
            domains: group.domain_count() as i32,
            accounts: group.accounts.len() as i32,
            expanded: group.domain == open,
        })
        .collect();
    store.set_groups(ModelRc::new(VecModel::from(rows)));

    let shown = SHOWN.with(|slot| slot.borrow().clone());
    let accounts: Vec<LoginAccountRow> = groups
        .iter()
        .find(|group| group.domain == open)
        .map(|group| {
            group
                .accounts
                .iter()
                .map(|entry| account_row(entry, &shown, backend))
                .collect()
        })
        .unwrap_or_default();
    store.set_accounts(ModelRc::new(VecModel::from(accounts)));
}

/// One account of the list. The password is only read for the one whose eye
/// is open.
fn account_row(entry: &Entry, shown: &str, backend: &Backend) -> LoginAccountRow {
    let revealed = shown == entry.id;
    let password = if revealed {
        backend
            .site_login(&entry.id)
            .map(|login| login.password.expose().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };

    LoginAccountRow {
        id: entry.id.as_str().into(),
        host: entry.host.as_str().into(),
        username: entry.username.as_str().into(),
        password: SharedString::from(password),
        revealed,
    }
}

/// Forgets what was open. Used when locking and when clearing the list.
pub fn forget() {
    OPEN.with(|slot| slot.borrow_mut().clear());
    SHOWN.with(|slot| slot.borrow_mut().clear());
}
