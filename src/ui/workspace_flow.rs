//! Áreas de trabalho com blocos flutuantes.
//!
//! Cada aba é um canvas com seus próprios blocos — terminal, arquivos e editor
//! lado a lado, arrastáveis e redimensionáveis. A geometria vive aqui e não na
//! interface: a UI manda deslocamentos e recebe posições já contidas nos
//! limites, o que mantém a regra de contenção num lugar só.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{AppWindow, BlockKind, BlockRow, ConnectionStore, WorkspaceStore, WorkspaceTab};
use crate::backend::Backend;

/// Tamanho mínimo de um bloco. Abaixo disso o cabeçalho não cabe e a janelinha
/// deixa de ser utilizável.
pub(super) const MIN_WIDTH: f32 = 260.0;
pub(super) const MIN_HEIGHT: f32 = 160.0;

#[derive(Default)]
pub(super) struct Workspaces {
    pub(super) tabs: Vec<Tab>,
    active: String,
    /// Bloco em foco. Guardado a parte da ordem de desenho para que focar nao
    /// precise reordenar a lista durante um gesto.
    focused: Option<String>,
    /// Tamanho util do canvas, informado pela interface.
    pub(super) canvas: (f32, f32),
    next_id: u32,
}

pub(super) struct Tab {
    pub(super) id: String,
    name: String,
    pub(super) blocks: Vec<Block>,
}

pub(super) struct Block {
    pub(super) id: String,
    kind: BlockKind,
    title: String,
    subtitle: String,
    pub(super) session: String,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) minimized: bool,
    /// Retangulo anterior, quando maximizado: sem guardar, sair do modo cheio
    /// teria de inventar um tamanho e o bloco nunca voltaria para onde estava.
    pub(super) restore: Option<(f32, f32, f32, f32)>,
}

thread_local! {
    pub(in crate::ui) static STATE: RefCell<Workspaces> = RefCell::new(Workspaces::default());
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_tabs(window);
    bind_blocks(window, backend);
    bind_canvas(window);
    super::workspace_actions::bind(window);

    publish(window);
}

fn bind_tabs(window: &AppWindow) {
    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_tab_created(move || {
        if let Some(window) = handle.upgrade() {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let tab = new_tab(&mut state);
                state.active = tab.id.clone();
                state.tabs.push(tab);
            });
            publish(&window);
        }
    });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_tab_selected(move |id| {
            if let Some(window) = handle.upgrade() {
                STATE.with(|state| state.borrow_mut().active = id.to_string());
                publish(&window);
            }
        });

    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_tab_closed(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.tabs.retain(|tab| tab.id != id.as_str());
            // Fechar a última área não cria outra: a faixa volta a ser só o
            // mais, e a próxima área nasce quando um bloco precisar dela.
            if state.active == id.as_str() {
                state.active = state
                    .tabs
                    .first()
                    .map(|tab| tab.id.clone())
                    .unwrap_or_default();
            }
        });
        publish(&window);
    });
}

fn bind_blocks(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_moved(move |id, dx, dy| {
            let canvas = canvas_size();
            with_block(&handle, &id, |block| {
                block.x += dx;
                block.y += dy;
                // Mover sai do modo cheio: o bloco nao ocupa mais o canvas, e
                // manter a bandeira deixaria o botao oferecendo "restaurar"
                // para um bloco ja restaurado.
                block.restore = None;
                contain(block, canvas);
            });
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_resized(move |id, dx, dy| {
            let canvas = canvas_size();
            with_block(&handle, &id, |block| {
                block.width = (block.width + dx).max(MIN_WIDTH);
                block.height = (block.height + dy).max(MIN_HEIGHT);
                block.restore = None;
                contain(block, canvas);
            });
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_raised(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // Só marca o foco. Reordenar aqui trocaria o modelo no exato instante
            // em que a TouchArea capturou o ponteiro: o elemento seria recriado e a
            // captura se perderia, deixando arrastar e redimensionar sem efeito.
            STATE.with(|state| state.borrow_mut().focused = Some(id.to_string()));
            refresh_focus(&window);
        });

    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_block_settled(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // O gesto terminou: agora dá para trazer o bloco à frente de fato, que
        // no Slint é movê-lo para o fim do modelo, já que o desenho segue essa
        // ordem.
        let reordered = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let focused = state.focused.clone()?;
            let tab = active_tab_mut(&mut state)?;
            let index = tab.blocks.iter().position(|block| block.id == focused)?;
            if index + 1 == tab.blocks.len() {
                return None;
            }
            let block = tab.blocks.remove(index);
            tab.blocks.push(block);
            Some(())
        });

        if reordered.is_some() {
            publish(&window);
        }
    });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_minimize_toggled(move |id| {
            with_block(&handle, &id, |block| block.minimized = !block.minimized);
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_closed(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                if let Some(tab) = active_tab_mut(&mut state) {
                    tab.blocks.retain(|block| block.id != id.as_str());
                }
            });
            publish(&window);
        });

    // Destacar remove o bloco do canvas e abre a janela: o Slint nao reparenta
    // componente vivo, entao e destruir aqui e criar la. Nada se perde porque
    // a sessao mora em Rust.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<WorkspaceStore>()
        .on_block_detached(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };

            let found = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let tab = active_tab_mut(&mut state)?;
                let index = tab
                    .blocks
                    .iter()
                    .position(|block| block.id == id.as_str())?;
                let block = tab.blocks.remove(index);
                Some((block.session, block.title, block.kind))
            });

            let Some((session, title, kind)) = found else {
                return;
            };
            publish(&window);
            super::detach_flow::detach(&window, Arc::clone(&facade), &session, &title, kind);
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_open_connection(move || {
            // No workspace não se abre um terminal solto: escolhe-se uma conexão
            // salva, e dela nascem os blocos.
            if let Some(window) = handle.upgrade() {
                window.global::<ConnectionStore>().set_picker_open(true);
            }
        });
}

/// Altera um bloco e atualiza só a linha correspondente do modelo.
///
/// Trocar o modelo inteiro a cada evento destruía e recriava os `BlockFrame`,
/// e junto com eles a `TouchArea` que estava conduzindo o gesto — era o que
/// tornava arrastar e redimensionar um bloco praticamente impossível.
fn with_block(handle: &slint::Weak<AppWindow>, id: &str, apply: impl FnOnce(&mut Block)) {
    let Some(window) = handle.upgrade() else {
        return;
    };

    let updated = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let tab = active_tab_mut(&mut state)?;
        let index = tab.blocks.iter().position(|block| block.id == id)?;
        apply(&mut tab.blocks[index]);
        Some((
            index,
            to_row(&tab.blocks[index], index + 1 == tab.blocks.len()),
        ))
    });

    let Some((index, row)) = updated else {
        return;
    };
    window
        .global::<WorkspaceStore>()
        .get_blocks()
        .set_row_data(index, row);
}

pub(super) fn active_tab_mut(state: &mut Workspaces) -> Option<&mut Tab> {
    let active = state.active.clone();
    state.tabs.iter_mut().find(|tab| tab.id == active)
}
fn new_tab(state: &mut Workspaces) -> Tab {
    let id = next_id(state, "tab");
    let name = format!("Área {}", state.tabs.len() + 1);
    Tab {
        id,
        name,
        blocks: Vec::new(),
    }
}

/// Cria o bloco de terminal de uma sessao recem-aberta.
///
/// Chamado pelo `session_flow` quando a conexao sobe. Sem isto a sessao
/// existia em Rust, a aba de conexoes dizia "conectado", e o workspace
/// continuava vazio -- que foi exatamente o sintoma relatado.
///
/// Garante uma aba: num workspace sem abas o bloco nao teria onde morar.
pub fn open_session_block(window: &AppWindow, session_id: &str, label: &str, kind: BlockKind) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();

        if state.tabs.is_empty() {
            let tab = new_tab(&mut state);
            state.active = tab.id.clone();
            state.tabs.push(tab);
        }

        let id = next_id(&mut state, "block");
        // Cascata a partir do canto: blocos empilhados exatamente no mesmo
        // ponto parecem um so, e o usuario nao percebe que abriu a segunda
        // sessao.
        let count = active_tab_mut(&mut state)
            .map(|tab| tab.blocks.len())
            .unwrap_or(0) as f32;
        let offset = (count % 6.0) * 28.0;

        let block = Block {
            id: id.clone(),
            kind,
            title: label.to_string(),
            // Sem subtitulo: o ponto colorido na barra ja diz o tipo, e o
            // texto competia com o titulo pela mesma linha estreita.
            subtitle: String::new(),
            session: session_id.to_string(),
            x: 32.0 + offset,
            y: 32.0 + offset,
            width: 720.0,
            height: 420.0,
            minimized: false,
            restore: None,
        };

        if let Some(tab) = active_tab_mut(&mut state) {
            tab.blocks.push(block);
        }
        state.focused = Some(id);
    });

    publish(window);
}

fn next_id(state: &mut Workspaces, prefix: &str) -> String {
    state.next_id += 1;
    format!("{prefix}-{}", state.next_id)
}

pub(super) fn publish(window: &AppWindow) {
    STATE.with(|state| {
        let state = state.borrow();

        let tabs: Vec<WorkspaceTab> = state
            .tabs
            .iter()
            .map(|tab| WorkspaceTab {
                id: tab.id.as_str().into(),
                name: tab.name.as_str().into(),
            })
            .collect();

        let active = state.active.clone();
        let blocks: Vec<BlockRow> = state
            .tabs
            .iter()
            .find(|tab| tab.id == active)
            .map(|tab| {
                let top = tab.blocks.len();
                tab.blocks
                    .iter()
                    .enumerate()
                    .map(|(index, block)| to_row(block, index + 1 == top))
                    .collect()
            })
            .unwrap_or_default();

        window
            .global::<WorkspaceStore>()
            .set_tabs(ModelRc::new(VecModel::from(tabs)));
        window
            .global::<WorkspaceStore>()
            .set_active_tab(active.as_str().into());
        window
            .global::<WorkspaceStore>()
            .set_hint("Conecte um perfil ou abra um bloco para começar a montar esta área.".into());
        window
            .global::<WorkspaceStore>()
            .set_blocks(ModelRc::new(VecModel::from(blocks)));
    });
}

/// Converte um bloco para a linha que a interface desenha. O bloco no topo da
/// pilha é o que está em foco.
fn to_row(block: &Block, on_top: bool) -> BlockRow {
    BlockRow {
        id: block.id.as_str().into(),
        kind: block.kind,
        title: block.title.as_str().into(),
        subtitle: block.subtitle.as_str().into(),
        session: block.session.as_str().into(),
        x: block.x,
        y: block.y,
        width: block.width,
        height: block.height,
        minimized: block.minimized,
        maximized: block.restore.is_some(),
        active: on_top,
        // Preenchidos depois, por `refresh_status`: aqui nao ha backend, e
        // o estado da sessao muda muito mais vezes do que a geometria.
        phase: SharedString::new(),
        status: SharedString::new(),
    }
}

/// Atualiza só a marca de foco das linhas, sem trocar o modelo.
fn refresh_focus(window: &AppWindow) {
    let rows = window.global::<WorkspaceStore>().get_blocks();
    STATE.with(|state| {
        let state = state.borrow();
        let Some(tab) = state.tabs.iter().find(|tab| tab.id == state.active) else {
            return;
        };
        for (index, block) in tab.blocks.iter().enumerate() {
            let focused = state.focused.as_deref() == Some(block.id.as_str());
            rows.set_row_data(index, to_row(block, focused));
        }
    });
}

fn canvas_size() -> (f32, f32) {
    STATE.with(|state| state.borrow().canvas)
}

/// Mantém o bloco dentro do canvas.
///
/// O tamanho é ajustado antes da posição: um bloco maior que a área precisa
/// encolher, senão empurrá-lo para dentro só esconderia a outra ponta. Um
/// canvas ainda sem medida deixa o bloco em paz.
fn contain(block: &mut Block, canvas: (f32, f32)) {
    let (width, height) = canvas;
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    block.width = block.width.min(width).max(MIN_WIDTH);
    block.height = block.height.min(height).max(MIN_HEIGHT);
    block.x = block.x.clamp(0.0, (width - block.width).max(0.0));
    block.y = block.y.clamp(0.0, (height - block.height).max(0.0));
}

/// A interface informa o tamanho do canvas; blocos que ficaram fora voltam.
fn bind_canvas(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_canvas_resized(move |width, height| {
            let Some(window) = handle.upgrade() else {
                return;
            };

            let changed = STATE.with(|state| {
                let mut state = state.borrow_mut();
                if state.canvas == (width, height) {
                    return false;
                }
                state.canvas = (width, height);

                let canvas = state.canvas;
                let Some(tab) = active_tab_mut(&mut state) else {
                    return false;
                };
                for block in tab.blocks.iter_mut() {
                    contain(block, canvas);
                }
                true
            });

            if changed {
                publish(&window);
            }
        });
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;

/// Atualiza o estado da sessão em cada bloco, sem trocar o modelo.
///
/// Separado de `publish` porque ali não há backend, e porque o estado de uma
/// sessão muda muito mais vezes do que a geometria de um bloco: republicar a
/// lista inteira a cada aviso de redesenho descartaria o modelo a cada quadro.
pub(super) fn refresh_status(window: &AppWindow, backend: &Backend) {
    let rows = window.global::<WorkspaceStore>().get_blocks();

    for index in 0..rows.row_count() {
        let Some(mut row) = rows.row_data(index) else {
            continue;
        };

        let phase = backend.session_phase(row.session.as_str());
        let status = backend
            .session_status(row.session.as_str())
            .unwrap_or_default();

        if row.phase == phase && row.status == status {
            continue;
        }

        row.phase = phase.into();
        row.status = status.into();
        rows.set_row_data(index, row);
    }
}

/// Remove o bloco que mostra uma sessão, se houver.
///
/// Usado ao tentar de novo: a sessão que falhou é descartada e a nova nasce
/// com outro id, então o bloco antigo ficaria apontando para uma sessão que
/// não existe mais.
pub(super) fn close_session_block(window: &AppWindow, session_id: &str) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if let Some(tab) = active_tab_mut(&mut state) {
            tab.blocks.retain(|block| block.session != session_id);
        }
    });
    publish(window);
}
