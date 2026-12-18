//! Uso por IA: permissões, a pergunta na tela e a atividade.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use slint::winit_030::{winit::window::UserAttentionType, WinitWindowAccessor};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::{AgentAsk, AgentEventRow, AgentQuestionRow, AgentServerRow, AgentStore, AppWindow};
use crate::backend::{AgentAnswer, AgentEvent, AgentQuestion, Backend, QuestionKind};
use crate::libs::models::{AgentAccess, AgentMode, AgentServer, ConnectionProtocol};

/// Os pedidos chegam por outra thread; aqui só se consulta se há algum.
const CHECK_INTERVAL: Duration = Duration::from_millis(300);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let store = window.global::<AgentStore>();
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
    let mut seen = None;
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

fn check(window: &AppWindow, backend: &Backend, seen: &mut Option<u64>) {
    let store = window.global::<AgentStore>();
    let question = backend.agent_question().map(to_question);
    let question = question.unwrap_or_default();
    if store.get_question().id != question.id {
        if question.kind != AgentAsk::None {
            // O usuário está olhando a IA, e não esta janela.
            window.window().with_winit_window(|window| {
                window.request_user_attention(Some(UserAttentionType::Critical));
            });
        }
        store.set_question(question);
    }

    let connected: SharedString = backend.agent_connected().join(", ").into();
    if store.get_connected() != connected {
        store.set_connected(connected);
    }
    let revision = backend.agent_revision();
    if *seen != Some(revision) {
        *seen = Some(revision);
        let rows: Vec<_> = backend.agent_activity().iter().map(to_event).collect();
        store.set_events(ModelRc::new(VecModel::from(rows)));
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
    let store = window.global::<AgentStore>();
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
    let store = window.global::<AgentStore>();
    store.set_error(error.to_string().into());
}

fn read(backend: &Backend) -> Result<(bool, Vec<AgentServerRow>)> {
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
            AgentServerRow {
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

fn to_question(question: AgentQuestion) -> AgentQuestionRow {
    let (kind, detail, free) = match &question.kind {
        QuestionKind::Connect { free } => (AgentAsk::Connect, String::new(), *free),
        QuestionKind::Command(command) => (AgentAsk::Command, visible_command(command), false),
        QuestionKind::Host { fingerprint } => (AgentAsk::Host, fingerprint.clone(), false),
    };
    AgentQuestionRow {
        id: i32::try_from(question.id).unwrap_or_default(),
        kind,
        server: question.server.into(),
        agent: question.agent.into(),
        detail: detail.into(),
        free,
    }
}

fn to_event(event: &AgentEvent) -> AgentEventRow {
    AgentEventRow {
        time: event.time.as_str().into(),
        agent: event.agent.as_str().into(),
        server: event.server.as_str().into(),
        action: visible_command(&event.action).into(),
        outcome: event.outcome.as_str().into(),
        output: event.output.as_str().into(),
    }
}

/// O comando como ele é: o que não se vê vira texto, para ninguém aprovar uma
/// linha escondida ou escrita de trás para frente.
fn visible_command(command: &str) -> String {
    let mut shown = String::with_capacity(command.len());
    for letter in command.chars() {
        match letter {
            '\n' => shown.push_str("⏎\n"),
            ' ' => shown.push(' '),
            hidden if is_hidden(hidden) => {
                let _ = write!(shown, "‹U+{:04X}›", u32::from(hidden));
            }
            plain => shown.push(plain),
        }
    }
    shown
}

fn is_hidden(letter: char) -> bool {
    letter.is_control()
        || letter.is_whitespace()
        || matches!(letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// O executável em uso: é ele que fala a mesma versão do canal.
fn register_command() -> String {
    let program = std::env::current_exe().unwrap_or_else(|_| "openptl".into());
    format!("claude mcp add openptl -- \"{}\" mcp", program.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_command_stays_hidden() {
        for (command, shown) in [
            ("ls -la /tmp # ação", "ls -la /tmp # ação"),
            ("echo a\nrm x", "echo a⏎\nrm x"),
            ("echo a\r\trm", "echo a‹U+000D›‹U+0009›rm"),
            ("a\u{202e}b\u{200b}c", "a‹U+202E›b‹U+200B›c"),
            ("a\u{a0}b\u{1b}[2K", "a‹U+00A0›b‹U+001B›[2K"),
        ] {
            assert_eq!(visible_command(command), shown);
        }
    }

    #[test]
    fn each_question_becomes_its_own_dialog() {
        let row = |kind| {
            to_question(AgentQuestion {
                id: 7,
                kind,
                server: "Loja".into(),
                agent: "Claude".into(),
            })
        };
        let connect = row(QuestionKind::Connect { free: true });
        assert!(connect.kind == AgentAsk::Connect && connect.free && connect.id == 7);
        let command = row(QuestionKind::Command("a\nb".into()));
        assert_eq!(
            (command.kind, command.detail.as_str()),
            (AgentAsk::Command, "a⏎\nb")
        );
        assert_eq!(AgentQuestionRow::default().kind, AgentAsk::None);
    }
}
