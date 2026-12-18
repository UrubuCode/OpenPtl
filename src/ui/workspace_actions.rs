//! Maximizar um bloco.
//!
//! Em arquivo próprio porque `workspace_flow` já está no limite de linhas e
//! cuida de outra coisa: abas, arrasto e o ciclo de vida dos blocos.

use slint::ComponentHandle;

use super::workspace_flow::{active_tab_mut, publish, STATE};
use super::{AppWindow, WorkspaceStore};

/// Liga maximizar e arrumar.
pub fn bind(window: &AppWindow) {
    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_blocks_tidied(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let (width, height) = state.canvas;
            let Some(tab) = active_tab_mut(&mut state) else {
                return;
            };
            let slots = super::workspace_layout::tidy(width, height, tab.blocks.len());
            for (block, slot) in tab.blocks.iter_mut().zip(slots) {
                // Arrumar tem de desminimizar: um bloco com vaga no mosaico e
                // ainda enrolado deixa um buraco na grade.
                block.minimized = false;
                // E sai do modo cheio: o mosaico substituiu o retangulo
                // guardado, entao "restaurar" devolveria o bloco a um tamanho
                // que o usuario nunca escolheu.
                block.restore = None;
                (block.x, block.y, block.width, block.height) = slot;
            }
        });
        publish(&window);
    });
    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_maximize_toggled(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };

            STATE.with(|state| {
                let mut state = state.borrow_mut();
                let (canvas_width, canvas_height) = state.canvas;
                let Some(tab) = active_tab_mut(&mut state) else {
                    return;
                };
                let Some(block) = tab.blocks.iter_mut().find(|block| block.id == id.as_str())
                else {
                    return;
                };

                match block.restore.take() {
                    // Segundo clique: volta exatamente ao retângulo anterior.
                    Some((x, y, width, height)) => {
                        block.x = x;
                        block.y = y;
                        block.width = width;
                        block.height = height;
                    }
                    None => {
                        block.restore = Some((block.x, block.y, block.width, block.height));
                        // Maximizar desminimiza: um bloco em modo cheio e ainda
                        // enrolado seria uma barra atravessando o canvas.
                        block.minimized = false;
                        block.x = 0.0;
                        block.y = 0.0;
                        block.width = canvas_width.max(super::workspace_flow::MIN_WIDTH);
                        block.height = canvas_height.max(super::workspace_flow::MIN_HEIGHT);
                    }
                }
            });

            publish(&window);
        });
}
