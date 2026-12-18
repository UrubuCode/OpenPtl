//! O que liga um bloco a sessao que ele mostra.
//!
//! Fora de `workspace_flow.rs`, que cuida de geometria e de abas: la o bloco
//! e um retangulo, aqui ele e a janela de uma conexao. O arquivo tambem ja
//! nao cabia no limite de linhas.

use slint::{ComponentHandle, Model};

use super::workspace_flow::{active_tab_mut, publish, STATE};
use super::{AppWindow, WorkspaceStore};
use crate::backend::Backend;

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
