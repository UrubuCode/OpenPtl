//! Blocos destacados em janelas próprias.
//!
//! O Slint impõe duas coisas que moldam este arquivo:
//!
//! **Globais não são compartilhados entre janelas.** Cada janela tem a própria
//! instância, então a janela destacada não lê o `SessionStore` do `AppWindow`.
//! Ela recebe tudo por propriedade, e quem as preenche é o Rust.
//!
//! **O Slint não reparenta componente vivo.** Destacar não é mover o bloco: é
//! destruí-lo no canvas e criar um equivalente na janela nova. Isso só não
//! perde nada porque a sessão mora em Rust — a grade pertence à sessão, não ao
//! bloco, exatamente para suportar isto.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, BlockKind, BlockWindow, HostChallenge, SessionStore, TermLine};
use crate::backend::Backend;

thread_local! {
    /// Janelas abertas, por id de sessão.
    ///
    /// `thread_local` e não global: janela do Slint só existe na thread do
    /// laço de eventos, e tentar guardá-la em outro lugar seria mentir sobre
    /// onde ela pode ser tocada.
    static DETACHED: RefCell<HashMap<String, BlockWindow>> = RefCell::new(HashMap::new());
}

/// Tira um bloco do canvas e abre a janela dele.
pub fn detach(
    main: &AppWindow,
    backend: Arc<Backend>,
    session_id: &str,
    label: &str,
    kind: BlockKind,
) {
    // Já destacado: traz a janela existente para a frente em vez de abrir
    // outra para a mesma sessão.
    let already = DETACHED.with(|open| {
        open.borrow()
            .get(session_id)
            .map(|window| {
                let _ = window.show();
                true
            })
            .unwrap_or(false)
    });
    if already {
        return;
    }

    let Ok(window) = BlockWindow::new() else {
        return;
    };

    // Janela nova nasce no tema padrao: global do Slint nao atravessa janela.
    super::theme_flow::apply_to_block(&window);

    window.set_session(session_id.into());
    window.set_label(label.into());
    window.set_kind(kind);

    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_input_sent(move |text, ctrl, alt, shift| {
        super::session_flow::send_key(&facade, &id, &text, ctrl, alt, shift);
    });

    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_surface_resized(move |width, height, cell_w, cell_h| {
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
        facade.agent_screen_resize(&id, cols.max(1) as u16, rows.max(1) as u16);
    });

    let main_handle = main.as_weak();
    let facade_for_reattach = Arc::clone(&backend);
    let id = session_id.to_string();
    let label_owned = label.to_string();
    window.on_reattach_requested(move || {
        close(&id);
        if let Some(main) = main_handle.upgrade() {
            let kind = if matches!(kind, BlockKind::Agent) {
                kind
            } else if facade_for_reattach.session_is_browsing(&id) {
                BlockKind::Files
            } else {
                BlockKind::Terminal
            };
            super::workspace_flow::open_session_block(&main, &id, &label_owned, kind);
        }
    });

    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_retry_requested(move || facade.session_retry(&id));

    // Responder na janela destacada chama o MESMO tratador da principal: a
    // chave pendente e uma so, e dois caminhos para aceita-la dariam duas
    // formas de gravar o mesmo host no cofre.
    let answering = main.as_weak();
    window.on_challenge_accepted(move || {
        if let Some(main) = answering.upgrade() {
            main.global::<SessionStore>().invoke_challenge_accepted();
        }
    });

    let answering = main.as_weak();
    window.on_challenge_rejected(move || {
        if let Some(main) = answering.upgrade() {
            main.global::<SessionStore>().invoke_challenge_rejected();
        }
    });
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_log_copied(move || super::connect_flow::copy_log(&facade, &id));

    super::detach_chrome::bind(&window);
    super::detach_files::bind(&window, main, Arc::clone(&backend), session_id);

    // Fechar a janela encerra a sessao, e nao so esconde a janela: deixar a
    // conexao viva sem nada que a mostre a tornaria impossivel de fechar.
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_close_requested(move || {
        close(&id);
        // A da IA cai sozinha por ficar sem bloco, em `agent_blocks`.
        if !matches!(kind, BlockKind::Agent) {
            facade.session_close(&id);
        }
    });

    // Alt+F4 e a barra de tarefas fecham pelo sistema, sem passar pelo nosso
    // botão: sem isto a janela sumia e a sessão continuava, fora da vista.
    let handle = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = handle.upgrade() {
            window.invoke_close_requested();
        }
        slint::CloseRequestResponse::HideWindow
    });
    // Lista a raiz na abertura, se a sessao ja estiver pronta: a janela de
    // arquivos nascia vazia, porque o `FileStore` do painel nao atravessa
    // para ca. Se ainda estiver conectando, quem lista e o aviso de
    // redesenho, assim que ela ficar pronta.
    if matches!(kind, BlockKind::Files) && backend.session_is_browsing(session_id) {
        window.set_listed(true);
        super::detach_files::list(&window, &backend, session_id, ".");
    }

    let _ = window.show();
    DETACHED.with(|open| {
        open.borrow_mut().insert(session_id.to_string(), window);
    });

    refresh(main, &backend);
}

pub fn is_open(session_id: &str) -> bool {
    DETACHED.with(|open| open.borrow().contains_key(session_id))
}

/// Fecha a janela de uma sessão, se houver.
pub fn close(session_id: &str) {
    DETACHED.with(|open| {
        if let Some(window) = open.borrow_mut().remove(session_id) {
            let _ = window.hide();
        }
    });
}

/// Empurra a grade para todas as janelas destacadas.
///
/// Chamado no mesmo aviso de redesenho da janela principal: a sessão é uma só,
/// e quem a desenha são todas as janelas que a mostram.
pub fn refresh(main: &AppWindow, backend: &Backend) {
    if DETACHED.with(|open| open.borrow().is_empty()) {
        return;
    }
    let connecting = backend.connecting();
    DETACHED.with(|open| {
        for (session_id, window) in open.borrow().iter() {
            let view = connecting.iter().find(|view| view.session == *session_id);
            window.set_connecting(view.is_some());
            if let Some(view) = view {
                window.set_progress(super::connect_flow::to_progress(view));
            }

            // A pergunta da chave segue a janela: quem destacou enquanto a
            // conexao subia ficaria sem onde responde-la.
            let challenge = main.global::<SessionStore>().get_challenge();
            window.set_challenge(if challenge.id == session_id.as_str() {
                challenge
            } else {
                HostChallenge::default()
            });

            if matches!(window.get_kind(), BlockKind::Files) {
                // Nada listado ainda e a sessao ja esta pronta: a tentativa
                // da abertura pegou a conexao no meio do caminho, e sem esta
                // segunda a janela ficaria parada no aviso para sempre.
                if !window.get_listed() && backend.session_is_browsing(session_id) {
                    window.set_listed(true);
                    super::detach_files::list(window, backend, session_id, ".");
                }

                // Fora isso, uma janela de arquivos nao tem grade: escrever o
                // estado por cima apagaria a listagem a cada aviso de
                // redesenho.
                continue;
            }

            let status = backend.session_status(session_id);
            window.set_status(status.clone().unwrap_or_default().into());

            let lines: Vec<TermLine> = match &status {
                // Enquanto não há grade, o estado é o conteúdo.
                Some(text) => vec![super::session_flow::plain_line(text)],
                None => backend
                    .terminal_rows(session_id)
                    .into_iter()
                    .map(super::session_flow::to_term_line)
                    .collect(),
            };
            window.set_lines(ModelRc::new(VecModel::from(lines)));

            // Ninguém digita no terminal da IA: sem cursor.
            let (col, row) = match window.get_kind() {
                BlockKind::Agent => (0, -1),
                _ => backend.terminal_cursor(session_id),
            };
            window.set_cursor_col(col);
            window.set_cursor_row(row);
        }
    });
}
