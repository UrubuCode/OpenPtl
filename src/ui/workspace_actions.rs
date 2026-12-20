//! Maximizing a block.
//!
//! In its own file because `workspace_flow` is already at the line limit and
//! handles something else: tabs, dragging and the life cycle of the blocks.

use slint::ComponentHandle;

use super::workspace_flow::{active_tab_mut, publish, STATE};
use super::{AppWindow, WorkspaceStore};

/// Wires maximize and tidy.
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
                // Tidying has to unminimize: a block with a slot in the tiling
                // that is still rolled up leaves a hole in the grid.
                block.minimized = false;
                // And it leaves full mode: the tiling replaced the stored
                // rectangle, so "restore" would return the block to a size the
                // user never chose.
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
                    // Second click: goes back exactly to the previous rectangle.
                    Some((x, y, width, height)) => {
                        block.x = x;
                        block.y = y;
                        block.width = width;
                        block.height = height;
                    }
                    None => {
                        block.restore = Some((block.x, block.y, block.width, block.height));
                        // Maximizing unminimizes: a block in full mode that is
                        // still rolled up would be a bar crossing the canvas.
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
