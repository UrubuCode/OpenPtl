//! Fluxo das sessões SSH: conectar, confirmar host, teclado e tamanho.
//!
//! Escreve só no `SessionStore`. A regra do produto está aqui, visível: host
//! desconhecido NÃO conecta — a interface mostra a impressão digital e espera a
//! confirmação, e só então a chave vai para o cofre e a conexão é tentada de
//! novo.

use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{
    AppWindow, BlockKind, HostChallenge, Section, SessionRow, SessionStore, ShellStore, TermLine,
    TermSpan,
};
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
    let slot_for_redraw = Arc::clone(&pending);
    backend.on_terminal_output(move || {
        let facade = Arc::clone(&facade);
        let slot_for_redraw = Arc::clone(&slot_for_redraw);
        let _ = handle.upgrade_in_event_loop(move |window| {
            refresh_terminal(&window, &facade, &slot_for_redraw);
            // As janelas destacadas mostram a MESMA sessao: o aviso e um so e
            // precisa alcancar todas, senao a destacada abre e congela.
            super::detach_flow::refresh(&facade);
            super::files_flow::refresh(&window, &facade);
            super::workspace_session::refresh_status(&window, &facade);
        });
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_connect_requested(move |profile_id| {
            if let Some(window) = handle.upgrade() {
                start_session(&window, &facade, &slot, &profile_id, false);
            }
        });

    // "Abrir arquivos" e um pedido DIFERENTE, nao o mesmo com outro rotulo: o
    // mesmo perfil costuma suportar SSH e SFTP, e so o clique diz qual deles o
    // usuario quer. Os dois chamarem `connect-requested` jogava a escolha fora
    // e sempre abria terminal.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_browse_requested(move |profile_id| {
            if let Some(window) = handle.upgrade() {
                start_session(&window, &facade, &slot, &profile_id, true);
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
    let waiting = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_retry_requested(move |session, browse| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // O perfil vem da sessão que falhou: o bloco só conhece o id dela,
            // e pedir o perfil à interface obrigaria a carregá-lo num campo só
            // para este botão.
            let Some(profile) = facade.session_profile(&session) else {
                return;
            };
            facade.session_close(&session);
            super::workspace_session::close_session_block(&window, &session);
            start_session(&window, &facade, &waiting, &profile, browse);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_terminal_input_sent(move |text, ctrl, alt, shift| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // O PRIMEIRO parametro e o texto digitado, nao o id: o bloco chama
            // `terminal-input-sent(text, ctrl, alt)`. A sessao vem do store.
            let session = window.global::<SessionStore>().get_active().to_string();
            if session.is_empty() {
                return;
            }

            send_key(&facade, &session, &text, ctrl, alt, shift);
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

/// Publica a grade da sessão ativa, e trata o que chegou do segundo plano.
fn refresh_terminal(window: &AppWindow, backend: &Backend, pending: &Mutex<PendingHost>) {
    // Um host esperando confirmacao chega por aqui: a tarefa assincrona o
    // enfileira e avisa, e e neste ponto, ja no laco de eventos, que a modal
    // pode ser aberta.
    if let Some((session_id, detail)) = backend.take_pending_challenge() {
        let store = window.global::<SessionStore>();

        // A chave apresentada fica em Rust, nao no global: a interface so
        // precisa da impressao digital, e a chave e o que sera gravado se o
        // usuario aceitar.
        if let Ok(mut slot) = pending.lock() {
            // O PERFIL, nao a sessao: a retentativa chama `connect-requested`,
            // que recebe perfil.
            slot.profile_id = backend
                .session_profile(&session_id)
                .unwrap_or_else(|| session_id.clone());
            slot.host = Some(detail.presented.clone());
        }
        store.set_challenge(HostChallenge {
            active: true,
            id: store.get_active(),
            host: detail.host.clone().into(),
            port: detail.port.to_string().into(),
            key_type: detail.key_type.clone().into(),
            fingerprint: detail.fingerprint.clone().into(),
            known_hosts_path: SharedString::new(),
        });
        store.set_status_message(
            if detail.changed {
                format!(
                    "A chave de {} MUDOU. Antes: {}. Pode ser troca legitima do servidor, pode ser alguem no meio do caminho.",
                    detail.host,
                    detail.known_fingerprint.as_deref().unwrap_or("desconhecida")
                )
            } else {
                format!("Servidor {} ainda nao confirmado neste cofre.", detail.host)
            }
            .into(),
        );
    }

    let session = window.global::<SessionStore>().get_active().to_string();
    if session.is_empty() {
        return;
    }

    // Enquanto nao ha grade, o bloco mostra o estado em texto: ficar vazio
    // durante o handshake parecia que nada tinha acontecido.
    if let Some(status) = backend.session_status(&session) {
        window
            .global::<SessionStore>()
            .set_status_message(status.clone().into());
        window
            .global::<SessionStore>()
            .set_terminal_lines(ModelRc::new(VecModel::from(vec![plain_line(&status)])));
        return;
    }

    let lines: Vec<TermLine> = backend
        .terminal_rows(&session)
        .into_iter()
        .map(to_term_line)
        .collect();

    let store = window.global::<SessionStore>();
    store.set_terminal_lines(ModelRc::new(VecModel::from(lines)));

    let (col, row) = backend.terminal_cursor(&session);
    store.set_terminal_cursor_col(col);
    store.set_terminal_cursor_row(row);
}

fn rgb((r, g, b): (u8, u8, u8)) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

/// Uma linha de texto sem cor, para mostrar estado onde a grade ainda não há.
pub(super) fn plain_line(text: &str) -> TermLine {
    TermLine {
        spans: ModelRc::new(VecModel::from(vec![TermSpan {
            text: text.into(),
            foreground: -1,
            background: -1,
            foreground_rgb: rgb((0, 0, 0)),
            background_rgb: rgb((0, 0, 0)),
            bold: false,
            inverse: false,
            cells: text.chars().count() as i32,
        }])),
    }
}

/// Uma linha da grade, como o Slint a desenha.
pub(super) fn to_term_line(row: crate::libs::terminal::Row) -> TermLine {
    TermLine {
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
    }
}

/// Resolve a tecla entre atalho do aplicativo e entrada para o shell.
pub(super) fn send_key(
    backend: &Backend,
    session: &str,
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
) {
    use crate::libs::shortcuts::Shortcut;
    use crate::libs::terminal_keys::encode;

    // O atalho configurado vem primeiro: se o usuário trocou "colar" para
    // outra tecla, é a dele que vale, e não a combinação de fábrica que
    // estava embutida no tradutor de teclas.
    match super::shortcuts_flow::terminal_action(text, ctrl, shift, alt) {
        Some(Shortcut::TerminalPaste) => return paste(backend, session),
        // Copiar espera a seleção de texto, que ainda não existe no terminal.
        Some(Shortcut::TerminalCopy) => return,
        _ => {}
    }

    // Shift+Insert cola e fica fora da tabela: é o atalho tradicional do X, e
    // muita gente só conhece esse. Oferecê-lo para redefinição seria oferecer
    // também a chance de perder um costume que não é nosso.
    if shift && text == "\u{F727}" {
        return paste(backend, session);
    }

    let bytes = encode(text, ctrl, alt);
    if !bytes.is_empty() {
        backend.session_send(session, bytes);
    }
}

/// Cola o conteúdo da área de transferência na sessão.
fn paste(backend: &Backend, session: &str) {
    let bytes = super::clipboard::paste_bytes();
    if !bytes.is_empty() {
        backend.session_paste(session, bytes);
    }
}

/// Abre uma sessão e o bloco que a mostra.
///
/// O bloco abre AGORA, com a sessão em "conectando", e o handshake segue em
/// segundo plano: fazê-lo aqui congelava a janela os segundos que a conexão
/// levasse, e o usuário não via nada acontecer nem sabia se o clique pegou.
fn start_session(
    window: &AppWindow,
    backend: &Backend,
    pending: &Arc<Mutex<PendingHost>>,
    profile_id: &str,
    browse_only: bool,
) {
    let store = window.global::<SessionStore>();

    match backend.session_open(profile_id, browse_only) {
        Ok(id) => {
            if let Ok(mut slot) = pending.lock() {
                *slot = PendingHost::default();
            }
            store.set_active(id.clone().into());
            store.set_status_message(SharedString::new());

            let label = backend
                .connection(profile_id)
                .map(|profile| format!("{}@{}", profile.username, profile.host))
                .unwrap_or_else(|_| "Sessao".to_string());

            let kind = if browse_only || backend.profile_is_browsing(profile_id) {
                BlockKind::Files
            } else {
                BlockKind::Terminal
            };
            super::workspace_flow::open_session_block(window, &id, &label, kind);
            window
                .global::<ShellStore>()
                .set_section(Section::Workspace);
            refresh_rows(window, backend);
        }
        Err(error) => {
            store.set_status_message(format!("{error}").into());
        }
    }
}
