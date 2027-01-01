//! AI use: permissions, the question on screen and the activity.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::{
    agent_blocks, connections_flow, keychain_flow, known_hosts_flow, AppAsk, AppEventRow,
    AppQuestionRow, AppServerRow, AppWindow, ApplicationsStore, ScopeRow,
};
use crate::backend::{
    visible_command, AgentAnswer, AgentEvent, AgentQuestion, Backend, QuestionKind,
};
use crate::lang;
use crate::libs::models::{AgentAccess, AgentMode, AgentServer, ConnectionProtocol};
use crate::permissions;

/// Requests and output arrive on another thread; here we only check whether there
/// is news. Short so the AI's terminal looks live.
const CHECK_INTERVAL: Duration = Duration::from_millis(120);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let store = window.global::<ApplicationsStore>();
    store.set_register_command(register_command().into());
    store.on_register_copied(|| super::clipboard::copy(&register_command()));

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_refresh_requested(move || {
        if let Some(window) = handle.upgrade() {
            refresh(&window, &facade);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_enabled_changed(move |enabled| {
        if let Some(window) = handle.upgrade() {
            change(&window, &facade, |access| access.enabled = enabled);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_manage_changed(move |allowed| {
        if let Some(window) = handle.upgrade() {
            let saved = facade.agent_manage_save(allowed);
            refresh(&window, &facade);
            if let Err(error) = saved {
                show_error(&window, &error);
            }
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_server_changed(move |id, allowed, free| {
        if let Some(window) = handle.upgrade() {
            change(&window, &facade, |access| {
                access.servers.retain(|server| *server.connection_id != *id);
                if allowed {
                    access.servers.push(AgentServer {
                        connection_id: id.to_string(),
                        mode: if free {
                            AgentMode::Free
                        } else {
                            AgentMode::Ask
                        },
                    });
                }
            });
        }
    });

    let facade = Arc::clone(&backend);
    store.on_cut_requested(move || facade.agent_cut());
    let facade = Arc::clone(&backend);
    store.on_refused(move |id| answer(&facade, id, AgentAnswer::Refuse));
    let facade = Arc::clone(&backend);
    store.on_allowed(move |id| answer(&facade, id, AgentAnswer::Allow));
    let facade = Arc::clone(&backend);
    store.on_all_allowed(move |id| answer(&facade, id, AgentAnswer::AllowAll));

    let timer = Timer::default();
    let handle = window.as_weak();
    let mut seen = Seen::default();
    timer.start(TimerMode::Repeated, CHECK_INTERVAL, move || {
        if let Some(window) = handle.upgrade() {
            check(&window, &backend, &mut seen);
        }
    });
    timer
}

fn answer(backend: &Backend, id: i32, answer: AgentAnswer) {
    if let Ok(id) = u64::try_from(id) {
        backend.agent_answer(id, answer);
    }
}

/// What the window already shows, so only what changed is redrawn.
/// Takes the window to the front, out of the taskbar if it was there.
#[cfg(not(target_os = "android"))]
fn come_forward(window: &AppWindow) {
    use slint::winit_030::{winit::window::UserAttentionType, WinitWindowAccessor};
    window.window().with_winit_window(|window| {
        window.set_minimized(false);
        window.focus_window();
        // Kept as well: if the system refuses the focus -- and Windows does
        // refuse it to a process without the foreground -- the taskbar is
        // what is left to notice.
        window.request_user_attention(Some(UserAttentionType::Critical));
    });
}

/// No AI channel is served on a phone, so no question is ever asked there.
#[cfg(target_os = "android")]
fn come_forward(_: &AppWindow) {}

#[derive(Default)]
struct Seen {
    activity: Option<u64>,
    screens: Option<u64>,
    changes: u64,
    blocks: agent_blocks::Shown,
}

fn check(window: &AppWindow, backend: &Backend, seen: &mut Seen) {
    let store = window.global::<ApplicationsStore>();
    let question = backend.agent_question().map(to_question);
    let mut question = question.unwrap_or_default();
    let shown = store.get_question().id;
    if shown != 0 && shown != question.id {
        // A question never turns into another under the pointer: the box closes, and
        // the next one opens from the start, with the whole safety deadline.
        question = AppQuestionRow::default();
    }
    if store.get_question().id != question.id {
        if question.kind != AppAsk::None {
            // Bring the window out and put it in front. Flashing the
            // taskbar alone was not enough: the person is looking at the
            // AI client, the question is HERE, and a request that waits
            // behind another window reads to them as the bridge hanging.
            window.show().ok();
            come_forward(window);
        }
        store.set_question(question);
    }

    let connected: SharedString = backend.agent_connected().join(", ").into();
    if store.get_connected() != connected {
        store.set_connected(connected);
    }
    let revision = backend.agent_revision();
    if seen.activity != Some(revision) {
        seen.activity = Some(revision);
        let rows: Vec<_> = backend.agent_activity().iter().map(to_event).collect();
        store.set_events(ModelRc::new(VecModel::from(rows)));
    }
    let changes = backend.agent_changes();
    if seen.changes != changes {
        seen.changes = changes;
        connections_flow::refresh(window, backend);
        keychain_flow::refresh(window, backend);
        known_hosts_flow::refresh(window, backend);
        refresh(window, backend);
    }
    // With no screen there is nothing to check; with some, the user may have
    // closed the block, and that does not touch the revision.
    let revision = backend.agent_screens_revision();
    if seen.screens != Some(revision) || agent_blocks::closed_by_user(&seen.blocks) {
        agent_blocks::sync(window, backend, &mut seen.blocks);
        seen.screens = Some(revision);
    }
}

fn change(window: &AppWindow, backend: &Backend, edit: impl FnOnce(&mut AgentAccess)) {
    let saved = backend.agent_access().and_then(|mut access| {
        edit(&mut access);
        backend.agent_access_save(&access)
    });
    refresh(window, backend);
    if let Err(error) = saved {
        show_error(window, &error);
    }
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    let store = window.global::<ApplicationsStore>();
    store.set_manage(backend.agent_manage().unwrap_or_default());
    match read(backend) {
        Ok((enabled, rows)) => {
            store.set_enabled(enabled);
            store.set_servers(ModelRc::new(VecModel::from(rows)));
            store.set_error(SharedString::new());
        }
        Err(error) => show_error(window, &error),
    }
}

fn show_error(window: &AppWindow, error: &anyhow::Error) {
    let store = window.global::<ApplicationsStore>();
    store.set_error(error.to_string().into());
}

fn read(backend: &Backend) -> Result<(bool, Vec<AppServerRow>)> {
    let access = backend.agent_access()?;
    let rows = backend
        .connections()?
        .iter()
        .filter(|profile| profile.supports(ConnectionProtocol::Ssh))
        .map(|profile| {
            let allowed = access
                .servers
                .iter()
                .find(|s| s.connection_id == profile.id);
            AppServerRow {
                id: profile.id.as_str().into(),
                name: profile.name.as_str().into(),
                address: format!("{}@{}:{}", profile.username, profile.host, profile.port).into(),
                allowed: allowed.is_some(),
                free: allowed.is_some_and(|server| server.mode == AgentMode::Free),
            }
        })
        .collect();
    Ok((access.enabled, rows))
}

fn to_question(question: AgentQuestion) -> AppQuestionRow {
    let mut scopes: Vec<ScopeRow> = Vec::new();
    let (kind, detail, free) = match &question.kind {
        QuestionKind::Connect { free } => (AppAsk::Connect, String::new(), *free),
        QuestionKind::Command(command) => (AppAsk::Command, visible_command(command), false),
        QuestionKind::Change {
            detail,
            destructive,
        } => {
            let kind = if *destructive {
                AppAsk::Delete
            } else {
                AppAsk::Change
            };
            (kind, detail.clone(), false)
        }
        QuestionKind::Host { fingerprint } => (AppAsk::Host, fingerprint.clone(), false),
        QuestionKind::Scopes { ids } => {
            scopes = ids
                .iter()
                .filter_map(|id| permissions::find(id))
                .map(|scope| ScopeRow {
                    id: scope.id.into(),
                    label: lang::tr(scope.label).into(),
                    caution: if scope.caution.is_empty() {
                        SharedString::new()
                    } else {
                        lang::tr(scope.caution).into()
                    },
                    group: lang::tr(scope.group.heading()).into(),
                    held: false,
                    covered: false,
                    per_connection: scope.per == permissions::Per::Connection,
                })
                .collect();
            (AppAsk::Scopes, String::new(), false)
        }
    };
    // A scope that carries a caution is one whose label alone would
    // promise a limit the code does not keep. That is exactly the case
    // where the person needs a second to read before the button works.
    let dangerous = scopes.iter().any(|scope| !scope.caution.is_empty());
    AppQuestionRow {
        id: i32::try_from(question.id).unwrap_or_default(),
        kind,
        server: question.server.into(),
        agent: question.agent.into(),
        detail: detail.into(),
        free,
        dangerous,
        scopes: ModelRc::new(VecModel::from(scopes)),
    }
}

fn to_event(event: &AgentEvent) -> AppEventRow {
    AppEventRow {
        time: event.time.as_str().into(),
        agent: event.agent.as_str().into(),
        server: event.server.as_str().into(),
        action: visible_command(&event.action).into(),
        outcome: event.outcome.as_str().into(),
        output: event.output.as_str().into(),
    }
}

/// The executable in use: it is the one that speaks the same version of the channel.
fn register_command() -> String {
    let program = std::env::current_exe().unwrap_or_else(|_| "openptl".into());
    format!("claude mcp add openptl -- \"{}\" mcp", program.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_becomes_its_own_dialog() {
        let row = |kind| {
            to_question(AgentQuestion {
                id: 7,
                kind,
                server: "Loja".into(),
                key: crate::libs::models::BUILTIN_MCP_KEY.into(),
                agent: "Claude".into(),
            })
        };
        let connect = row(QuestionKind::Connect { free: true });
        assert!(connect.kind == AppAsk::Connect && connect.free && connect.id == 7);
        let command = row(QuestionKind::Command("a\nb".into()));
        assert_eq!(
            (command.kind, command.detail.as_str()),
            (AppAsk::Command, "a⏎\nb")
        );
        let clear = row(QuestionKind::Change {
            detail: "tudo".into(),
            destructive: true,
        });
        assert!(clear.kind == AppAsk::Delete && clear.detail == "tudo");
        assert_eq!(AppQuestionRow::default().kind, AppAsk::None);
    }
}
