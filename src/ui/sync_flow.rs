//! Synchronization of the vault with Google Drive.
//!
//! Login, upload and download run on the runtime; progress arrives through the
//! shared reporter, read on a timer. No long step touches the drawing thread.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use super::{AppWindow, ServerRow, SyncStore};
use crate::backend::Backend;
use crate::libs::models::{SyncDestination, SyncTarget};

/// How often progress is read. The login waits for the user to act in the
/// browser, so one update per second is enough.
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

/// Destination choice and the GitHub pages.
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

/// Fetches the official list from the repository and merges it with the local
/// servers.
///
/// The query is asynchronous and the result comes back through the event loop:
/// failing here disturbs nothing, the application carries on with what the
/// vault already knows.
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

    // The code only matters while the login is waiting: once connected, it goes away.
    let state = reporter.state().filter(|state| github && !state.connected);
    let waiting = state.as_ref().filter(|state| state.status == "running");
    let code = waiting.and_then(|state| state.pending_user_code.clone());
    let url = waiting.and_then(|state| state.verification_url.clone());
    store.set_device_code(code.unwrap_or_default().into());
    store.set_device_url(url.unwrap_or_default().into());

    // The code message's key is not text for the user: the panel already shows
    // the code and the address.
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

    // A finished step releases the buttons: the final state arrives without progress.
    if reporter.current_progress().is_none() {
        window.global::<SyncStore>().set_busy(false);
    }
}

/// Account identification: the name when the server sends one, otherwise the email.
fn account_label(user: &crate::libs::models::SyncLoggedUser) -> String {
    let name = user.name.as_deref().unwrap_or_default().trim().to_owned();
    if !name.is_empty() {
        return name;
    }
    user.email.as_deref().unwrap_or_default().trim().to_owned()
}

/// Automatic synchronization preference of the vault that just opened. Read
/// only on opening and on switching: reading the encrypted file every half
/// second would be wasted work.
pub fn refresh_auto_sync(window: &AppWindow, backend: &Backend) {
    window
        .global::<SyncStore>()
        .set_auto_sync(backend.auto_sync_enabled());
}

/// List of authentication servers and which one is chosen.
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

/// Initials shown on the avatar. Slint cannot index a string, so the assembly
/// happens here.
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
