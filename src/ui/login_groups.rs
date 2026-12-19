//! A lista de logins agrupada por domínio.
//!
//! Separado de `site_logins_flow.rs` porque aquele arquivo já cuida do
//! formulário, da lixeira e das chaves de acesso, e porque o agrupamento tem
//! estado próprio: qual domínio está aberto e qual senha está à mostra.
//!
//! O que esta tela economiza não é decifragem — `site_logins.bin` é um
//! arquivo só, e abri-lo custa uma. É **desenho**: mil senhas eram mil
//! cartões montados de uma vez, e é isso que travava ao entrar na página.
//! Agrupadas por domínio, são dezenas.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, LoginAccountRow, LoginGroupRow, SiteLoginStore};
use crate::backend::Backend;
use crate::libs::domains::{self, Entry};

thread_local! {
    /// O domínio aberto, e a conta cuja senha está à mostra.
    ///
    /// Presentation state, então mora aqui e não no cofre. A senha em si
    /// nunca fica guardada: ela é buscada ao abrir o olho e sai do modelo ao
    /// fechar.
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
            // Buscar fecha o que estava aberto: o grupo aberto pode nem
            // existir no resultado novo.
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
                // Clicar no que já está aberto fecha.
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

/// Monta a lista agrupada e as contas do grupo aberto.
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

/// Uma conta da lista. A senha só é lida para a que está com o olho aberto.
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

/// Esquece o que estava aberto. Usado ao trancar e ao limpar a lista.
pub fn forget() {
    OPEN.with(|slot| slot.borrow_mut().clear());
    SHOWN.with(|slot| slot.borrow_mut().clear());
}
