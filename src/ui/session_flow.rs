//! Fluxo das sessões SSH: conectar, confirmar host, teclado e tamanho.
//!
//! Escreve só no `SessionStore`. A regra do produto está aqui, visível: host
//! desconhecido NÃO conecta — a interface mostra a impressão digital e espera a
//! confirmação, e só então a chave vai para o cofre e a conexão é tentada de
//! novo.

use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{
    AppWindow, HostChallenge, Section, SessionRow, SessionStore, ShellStore, TermLine, TermSpan,
};
use crate::backend::sessions::ConnectOutcome;
use crate::backend::Backend;
use crate::libs::known_hosts::TrustedHost;

/// O host que está esperando confirmação, e qual perfil o pediu.
///
/// Guardado em Rust e não no global: a chave apresentada não é dado de
/// apresentação, e a interface só precisa da impressão digital.
#[derive(Default)]
struct PendingHost {
    profile_id: String,
    host: Option<TrustedHost>,
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let pending: Arc<Mutex<PendingHost>> = Arc::new(Mutex::new(PendingHost::default()));

    // A saida chega numa tarefa da runtime; o Slint so pode ser tocado no laco
    // de eventos dele. `upgrade_in_event_loop` e a ponte que o CLAUDE.md manda
    // usar, e `as_weak` evita o ciclo que vazaria a janela.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    backend.on_terminal_output(move || {
        let facade = Arc::clone(&facade);
        let _ = handle.upgrade_in_event_loop(move |window| {
            refresh_terminal(&window, &facade);
        });
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_connect_requested(move |profile_id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<SessionStore>();
            store.set_status_message("Conectando...".into());

            match facade.session_open(&profile_id) {
                ConnectOutcome::Connected { id } => {
                    if let Ok(mut pending) = slot.lock() {
                        *pending = PendingHost::default();
                    }
                    store.set_active(id.clone().into());
                    store.set_status_message(SharedString::new());
                    refresh_rows(&window, &facade);

                    // Abre o bloco e leva para o workspace. Sem isto a sessao
                    // subia em Rust e a tela nao mudava: o usuario clicava em
                    // conectar e nada acontecia.
                    let label = facade
                        .connection(&profile_id)
                        .map(|profile| format!("{}@{}", profile.username, profile.host))
                        .unwrap_or_else(|_| "Sessao".to_string());
                    super::workspace_flow::open_session_block(&window, &id, &label);
                    window
                        .global::<ShellStore>()
                        .set_section(Section::Workspace);
                }
                ConnectOutcome::NeedsHostConfirmation {
                    host,
                    port,
                    key_type,
                    fingerprint,
                    known_fingerprint,
                    changed,
                    presented,
                } => {
                    if let Ok(mut pending) = slot.lock() {
                        pending.profile_id = profile_id.to_string();
                        pending.host = Some(presented);
                    }

                    // Chave trocada e host novo nao podem parecer a mesma coisa.
                    let aviso = if changed {
                        format!(
                            "A chave deste servidor MUDOU. Antes: {}. Pode ser troca legitima \
                             do servidor, pode ser alguem no meio do caminho.",
                            known_fingerprint.as_deref().unwrap_or("desconhecida")
                        )
                    } else {
                        "Servidor ainda nao confirmado neste cofre.".to_string()
                    };

                    store.set_challenge(HostChallenge {
                        active: true,
                        id: profile_id.clone(),
                        host: host.into(),
                        port: port.to_string().into(),
                        key_type: key_type.into(),
                        fingerprint: fingerprint.into(),
                        known_hosts_path: SharedString::new(),
                    });
                    store.set_status_message(aviso.into());
                }
                ConnectOutcome::Refused(reason) => {
                    store.set_status_message(reason.into());
                }
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_accepted(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<SessionStore>();

            let (profile_id, host) = match slot.lock() {
                Ok(mut pending) => (pending.profile_id.clone(), pending.host.take()),
                Err(_) => return,
            };
            let Some(host) = host else {
                return;
            };

            store.set_challenge(HostChallenge::default());

            if let Err(error) = facade.trust_host(&host) {
                store.set_status_message(format!("Falha ao gravar o host: {}", error).into());
                return;
            }

            // Grava e tenta de novo: agora a chave esta no cofre e o
            // verificador a reconhece.
            store.invoke_connect_requested(profile_id.into());
        });

    let handle = window.as_weak();
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_rejected(move || {
            if let Ok(mut pending) = slot.lock() {
                *pending = PendingHost::default();
            }
            if let Some(window) = handle.upgrade() {
                let store = window.global::<SessionStore>();
                store.set_challenge(HostChallenge::default());
                store.set_status_message("Conexao cancelada pelo usuario.".into());
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_terminal_input_sent(move |text, ctrl, _alt| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // O PRIMEIRO parametro e o texto digitado, nao o id: o bloco chama
            // `terminal-input-sent(text, ctrl, alt)`. A sessao vem do store.
            let session = window.global::<SessionStore>().get_active().to_string();
            if session.is_empty() {
                return;
            }

            let bytes = if ctrl {
                // Ctrl+letra vira o caractere de controle correspondente: e o
                // que faz Ctrl+C interromper em vez de digitar a letra c.
                text.chars()
                    .next()
                    .map(|ch| vec![(ch.to_ascii_uppercase() as u8).wrapping_sub(64)])
                    .unwrap_or_default()
            } else {
                text.as_bytes().to_vec()
            };

            if !bytes.is_empty() {
                facade.session_send(&session, bytes);
            }
        });

    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_terminal_resized(
        move |id, width, height, cell_w, cell_h| {
            let cols = if cell_w > 0.0 {
                (width / cell_w) as u32
            } else {
                80
            };
            let rows = if cell_h > 0.0 {
                (height / cell_h) as u32
            } else {
                24
            };
            facade.session_resize(&id, cols.max(1), rows.max(1));
        },
    );

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_closed(move |id| {
        facade.session_close(&id);
        if let Some(window) = handle.upgrade() {
            refresh_rows(&window, &facade);
        }
    });

    window.global::<SessionStore>().on_selected(move |id| {
        let _ = id;
    });

    refresh_rows(window, &backend);
}

fn refresh_rows(window: &AppWindow, backend: &Backend) {
    let rows: Vec<SessionRow> = backend
        .session_rows()
        .into_iter()
        .map(|(id, profile_id, label, connected_at)| SessionRow {
            id: id.into(),
            profile_id: profile_id.into(),
            kind: "ssh".into(),
            label: label.into(),
            connected_at: connected_at.into(),
        })
        .collect();

    window
        .global::<SessionStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}

/// Publica a grade da sessão ativa no `SessionStore`.
fn refresh_terminal(window: &AppWindow, backend: &Backend) {
    let session = window.global::<SessionStore>().get_active().to_string();
    if session.is_empty() {
        return;
    }

    let lines: Vec<TermLine> = backend
        .terminal_rows(&session)
        .into_iter()
        .map(|row| TermLine {
            spans: ModelRc::new(VecModel::from(
                row.spans
                    .into_iter()
                    .map(|span| TermSpan {
                        text: span.text.into(),
                        foreground: span.foreground,
                        background: span.background,
                        foreground_rgb: rgb(span.foreground_rgb),
                        background_rgb: rgb(span.background_rgb),
                        bold: span.bold,
                        inverse: span.inverse,
                        cells: span.cells,
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();

    window
        .global::<SessionStore>()
        .set_terminal_lines(ModelRc::new(VecModel::from(lines)));
}

fn rgb((r, g, b): (u8, u8, u8)) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}
