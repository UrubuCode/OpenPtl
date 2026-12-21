//! Maximizing and tidying free blocks.
//!
//! In its own file because `workspace_flow` handles something else: tabs and
//! the life cycle of the blocks. Both act on the free format only: a grid
//! already tiles, so there is nothing to tidy and nothing to maximize.

use slint::ComponentHandle;

use super::workspace_flow::{active_tab_mut, publish, STATE};
use super::workspace_model::{MIN_HEIGHT, MIN_WIDTH};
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
            let Some(tab) = active_tab_mut(&mut state).filter(|tab| !tab.is_grid()) else {
                return;
            };
            let slots = super::workspace_layout::tidy(width, height, tab.blocks.len());
            for (block, slot) in tab.blocks.iter_mut().zip(slots) {
                let Some(free) = block.free.as_mut() else {
                    continue;
                };
                // Tidying has to unminimize: a block with a slot in the tiling
                // that is still rolled up leaves a hole in the grid.
                free.minimized = false;
                // And it leaves full mode: the tiling replaced the stored
                // rectangle, so "restore" would return the block to a size the
                // user never chose.
                free.restore = None;
                (free.x, free.y, free.width, free.height) = slot;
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
                let Some(free) = active_tab_mut(&mut state)
                    .and_then(|tab| tab.blocks.iter_mut().find(|block| block.id == id.as_str()))
                    .and_then(|block| block.free.as_mut())
                else {
                    return;
                };

                match free.restore.take() {
                    // Second click: goes back exactly to the previous rectangle.
                    Some((x, y, width, height)) => {
                        free.x = x;
                        free.y = y;
                        free.width = width;
                        free.height = height;
                    }
                    None => {
                        free.restore = Some((free.x, free.y, free.width, free.height));
                        // Maximizing unminimizes: a block in full mode that is
                        // still rolled up would be a bar crossing the canvas.
                        free.minimized = false;
                        free.x = 0.0;
                        free.y = 0.0;
                        free.width = canvas_width.max(MIN_WIDTH);
                        free.height = canvas_height.max(MIN_HEIGHT);
                    }
                }
            });

            publish(&window);
        });
}
