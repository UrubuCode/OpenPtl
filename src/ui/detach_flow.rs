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

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, BlockKind, BlockWindow, FileRow, TermLine};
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

    super::detach_chrome::bind(&window);
    bind_files(&window, Arc::clone(&backend), session_id);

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

    // Lista a raiz na abertura: a janela de arquivos nascia vazia, porque o
    // `FileStore` do painel nao atravessa para ca.
    if matches!(kind, BlockKind::Files) {
        list(&window, &backend, session_id, ".");
    }

    let _ = window.show();
    DETACHED.with(|open| {
        open.borrow_mut().insert(session_id.to_string(), window);
    });

    refresh(&backend);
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
pub fn refresh(backend: &Backend) {
    DETACHED.with(|open| {
        for (session_id, window) in open.borrow().iter() {
            // Uma janela de arquivos nao tem grade: escrever o estado por cima
            // apagaria a listagem a cada aviso de redesenho, e a mensagem de
            // erro dela vem do proprio SFTP.
            if matches!(window.get_kind(), BlockKind::Files) {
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

/// Liga navegação e fechamento da janela de arquivos.
fn bind_files(window: &BlockWindow, backend: Arc<Backend>, session_id: &str) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_path_requested(move |path| {
        if let Some(window) = handle.upgrade() {
            list(&window, &facade, &id, &path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_parent_requested(move || {
        if let Some(window) = handle.upgrade() {
            let parent = Backend::sftp_parent(window.get_path().as_ref());
            list(&window, &facade, &id, &parent);
        }
    });
}

/// Lê um diretório remoto e publica as linhas nesta janela.
///
/// A janela destacada tem a própria lista: ela e o painel podem estar em
/// pastas diferentes, e compartilhar o `FileStore` faria uma arrastar a outra.
fn list(window: &BlockWindow, backend: &Backend, session_id: &str, path: &str) {
    match backend.sftp_list(session_id, path) {
        Ok(entries) => {
            let shown = entries
                .first()
                .map(|entry| Backend::sftp_parent(&entry.path))
                .unwrap_or_else(|| path.to_string());

            let rows: Vec<FileRow> = entries
                .into_iter()
                .map(|entry| FileRow {
                    name: entry.name.into(),
                    path: entry.path.into(),
                    is_dir: entry.is_dir,
                    size: if entry.is_dir {
                        SharedString::new()
                    } else {
                        super::files_flow::human_size(entry.size).into()
                    },
                    modified_at: entry.modified_at.into(),
                })
                .collect();

            window.set_path(shown.into());
            window.set_rows(ModelRc::new(VecModel::from(rows)));
            window.set_status(SharedString::new());
        }
        Err(error) => window.set_status(format!("{error}").into()),
    }
}
