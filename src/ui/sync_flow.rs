//! Sincronização do cofre com o Google Drive.
//!
//! Login, envio e recebimento rodam no runtime; o andamento chega pelo relator
//! compartilhado, lido num temporizador. Nenhuma etapa longa toca a thread de
//! desenho.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use super::{AppWindow, ServerRow, SyncStore};
use crate::backend::Backend;
use crate::libs::models::{SyncDestination, SyncTarget};

/// Cadência de leitura do andamento. O login espera ação do usuário no
/// navegador, então uma atualização por segundo basta.
const REFRESH_INTERVAL: Duration = Duration::from_millis(500);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let handle = window.as_weak();
    let logging_in = Arc::clone(&backend);
    window.global::<SyncStore>().on_login_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.global::<SyncStore>().set_busy(true);
            logging_in.sync_login();
        }
    });

    let handle = window.as_weak();
    let pushing = Arc::clone(&backend);
    window.global::<SyncStore>().on_push_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.global::<SyncStore>().set_busy(true);
            pushing.sync_push();
        }
    });

    let handle = window.as_weak();
    let pulling = Arc::clone(&backend);
    window.global::<SyncStore>().on_pull_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.global::<SyncStore>().set_busy(true);
            pulling.sync_pull();
        }
    });

    let cancelling = Arc::clone(&backend);
    window.global::<SyncStore>().on_cancel_requested(move || {
        cancelling.sync_cancel();
    });

    let handle = window.as_weak();
    let leaving = Arc::clone(&backend);
    window.global::<SyncStore>().on_logout_requested(move || {
        leaving.sync_logout();
        if let Some(window) = handle.upgrade() {
            refresh(&window, &leaving);
        }
    });

    let handle = window.as_weak();
    let choosing = Arc::clone(&backend);
    window.global::<SyncStore>().on_server_selected(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match choosing.select_auth_server(&id) {
            Ok(()) => refresh_servers(&window, &choosing),
            Err(error) => window
                .global::<SyncStore>()
                .set_message(format!("{error}").into()),
        }
    });

    bind_github(window, Arc::clone(&backend));
    refresh_servers(window, &backend);
    refresh_servers_from_repository(window, &backend);
    start_refresh(window, backend)
}

/// Escolha do destino e páginas do GitHub.
fn bind_github(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let choosing = Arc::clone(&backend);
    window
        .global::<SyncStore>()
        .on_destination_selected(move |github| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let destination = if github {
                SyncDestination::GitHub
            } else {
                SyncDestination::Drive
            };
            let target = SyncTarget {
                destination,
                repository: None,
            };
            if let Err(error) = choosing.set_sync_target(target) {
                window
                    .global::<SyncStore>()
                    .set_message(format!("{error}").into());
            }
            refresh(&window, &choosing);
        });

    let toggling = Arc::clone(&backend);
    let handle = window.as_weak();
    window
        .global::<SyncStore>()
        .on_auto_sync_toggled(move |enabled| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if let Err(error) = toggling.set_auto_sync(enabled) {
                window
                    .global::<SyncStore>()
                    .set_message(format!("{error}").into());
            }
            window
                .global::<SyncStore>()
                .set_auto_sync(toggling.auto_sync_enabled());
        });

    let handle = window.as_weak();
    window
        .global::<SyncStore>()
        .on_github_page_requested(move |kind| {
            if let Err(error) = backend.open_github_page(&kind) {
                if let Some(window) = handle.upgrade() {
                    window
                        .global::<SyncStore>()
                        .set_message(format!("{error}").into());
                }
            }
        });
}

/// Busca a lista oficial no repositório e mescla com os servidores locais.
///
/// A consulta é assíncrona e o resultado volta pelo event loop: falhar aqui
/// não atrapalha nada, o aplicativo segue com o que o cofre já conhece.
fn refresh_servers_from_repository(window: &AppWindow, backend: &Backend) {
    let handle = window.as_weak();
    backend.refresh_auth_servers(move |outcome| {
        let Ok(servers) = outcome else {
            return;
        };
        let _ = handle.upgrade_in_event_loop(move |window| {
            let rows: Vec<ServerRow> = servers
                .iter()
                .map(|server| ServerRow {
                    id: server.id.as_str().into(),
                    label: server.label.as_str().into(),
                    address: server.address.as_str().into(),
                })
                .collect();
            window
                .global::<SyncStore>()
                .set_servers(ModelRc::new(VecModel::from(rows)));
        });
    });
}

fn start_refresh(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let timer = Timer::default();
    let handle = window.as_weak();

    timer.start(TimerMode::Repeated, REFRESH_INTERVAL, move || {
        if let Some(window) = handle.upgrade() {
            refresh(&window, &backend);
        }
    });

    timer
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    let user = backend.sync_user();
    window.global::<SyncStore>().set_connected(user.is_some());
    let label = user.map(|user| account_label(&user)).unwrap_or_default();
    window
        .global::<SyncStore>()
        .set_initials(initials_of(&label).as_str().into());
    window
        .global::<SyncStore>()
        .set_account(label.as_str().into());

    let reporter = backend.sync_reporter();
    let github = backend.sync_target().destination == SyncDestination::GitHub;
    let store = window.global::<SyncStore>();
    store.set_github(github);
    store.set_install_url(backend.github_install_url().unwrap_or_default().into());
    store.set_status_line(backend.sync_status_line().into());

    // O código só vale enquanto o login espera: conectado, ele some.
    let state = reporter.state().filter(|state| github && !state.connected);
    let waiting = state.as_ref().filter(|state| state.status == "running");
    let code = waiting.and_then(|state| state.pending_user_code.clone());
    let url = waiting.and_then(|state| state.verification_url.clone());
    store.set_device_code(code.unwrap_or_default().into());
    store.set_device_url(url.unwrap_or_default().into());

    // A chave da mensagem do código não é texto para o usuário: o painel já
    // mostra o código e o endereço.
    let message = reporter.message().message;
    let message = if message == "sync_login_github_code" {
        String::new()
    } else {
        message
    };
    store.set_message(message.as_str().into());
    window.global::<SyncStore>().set_progress(
        reporter
            .current_progress()
            .map(|progress| progress.percent() as i32)
            .unwrap_or(0),
    );

    // Uma etapa concluída solta os botões: o estado final chega sem progresso.
    if reporter.current_progress().is_none() {
        window.global::<SyncStore>().set_busy(false);
    }
}

/// Identificação da conta: o nome quando o servidor manda um, senão o e-mail.
fn account_label(user: &crate::libs::models::SyncLoggedUser) -> String {
    let name = user.name.as_deref().unwrap_or_default().trim().to_owned();
    if !name.is_empty() {
        return name;
    }
    user.email.as_deref().unwrap_or_default().trim().to_owned()
}

/// Preferência de sincronização automática do cofre que acabou de abrir. Lida
/// só na abertura e na troca: ler o arquivo cifrado a cada meio segundo seria
/// trabalho à toa.
pub fn refresh_auto_sync(window: &AppWindow, backend: &Backend) {
    window
        .global::<SyncStore>()
        .set_auto_sync(backend.auto_sync_enabled());
}

/// Lista de servidores de autenticação e qual está escolhido.
pub fn refresh_servers(window: &AppWindow, backend: &Backend) {
    let Ok(servers) = backend.auth_servers() else {
        return;
    };
    let selected = backend
        .selected_auth_server()
        .map(|server| server.id)
        .unwrap_or_default();

    let rows: Vec<ServerRow> = servers
        .iter()
        .map(|server| ServerRow {
            id: server.id.as_str().into(),
            label: server.label.as_str().into(),
            address: server.address.as_str().into(),
        })
        .collect();

    window
        .global::<SyncStore>()
        .set_servers(ModelRc::new(VecModel::from(rows)));
    window
        .global::<SyncStore>()
        .set_selected_server(selected.as_str().into());
}

/// Iniciais mostradas no avatar. O Slint não indexa string, então a montagem
/// acontece aqui.
fn initials_of(label: &str) -> String {
    let mut parts = label.split_whitespace();
    let first = parts.next().and_then(|part| part.chars().next());
    let second = parts.next().and_then(|part| part.chars().next());

    match (first, second) {
        (Some(a), Some(b)) => format!("{a}{b}").to_uppercase(),
        (Some(a), None) => a.to_uppercase().to_string(),
        _ => "?".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::initials_of;

    #[test]
    fn two_names_give_two_letters() {
        assert_eq!(initials_of("Daniel Souza"), "DS");
    }

    #[test]
    fn one_name_gives_one_letter() {
        assert_eq!(initials_of("daniel"), "D");
    }

    #[test]
    fn an_email_uses_its_first_letter() {
        assert_eq!(initials_of("urubucode@gmail.com"), "U");
    }

    #[test]
    fn no_account_shows_a_question_mark() {
        assert_eq!(initials_of(""), "?");
        assert_eq!(initials_of("   "), "?");
    }
}
