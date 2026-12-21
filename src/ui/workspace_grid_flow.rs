//! The grid format in the interface: dragging a block onto another cell, and
//! switching a workspace between grid and free.
//!
//! The drag is the pointer's, not the operating system's. Slint 1.19 does have
//! `DragArea`/`DropArea`, but they are drag-and-drop in the OS sense: the
//! payload is an opaque `data-transfer`, the platform runs the gesture, and the
//! block under the pointer stops receiving pointer events. This needs only the
//! pointer and the layout, and `window_flow` already depends on the same fact
//! (events keep arriving outside the element while the button is held).
//!
//! Dropping on the middle of a cell swaps; dropping on an edge band splits the
//! cell and the block takes that half (`workspace_grid_zone`).
//!
//! The title bar reports the pointer in canvas coordinates, Rust finds the cell
//! under it and only marks rows while the gesture lasts: the model is not
//! swapped until the button is released, because that would recreate the
//! element and drop the capture (see `workspace_rows::update_rows`).
//!
//! Dividers: `Tab::cells` already returns them, with paths and positions, and
//! `Grid::set_divider` moves one. Nothing is drawn or wired for them, because
//! resizable dividers were not asked for (plan, P5). To add them: a
//! `DividerRow` struct, a `for` over it in `pages/workspace.slint`, and one
//! callback here that calls `set_divider` with the area from
//! `Workspaces::area` and then `update_rows`.

use slint::ComponentHandle;

use super::workspace_flow::{active_tab_mut, adopt, STATE};
use super::workspace_model::Drag;
use super::workspace_rows::{publish, update_rows};
use super::{AppWindow, WorkspaceStore};
use crate::libs::preferences;

pub fn bind(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_dragged(move |id, x, y| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if hover(id.as_str(), x, y) {
                update_rows(&window);
            }
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_drag_ended(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if drop_block(id.as_str()) {
                // The cells changed hands: this is the end of the gesture, so
                // the model may be replaced now.
                publish(&window);
            } else {
                update_rows(&window);
            }
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_format_toggled(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if let Some(free) = toggle_format() {
                // Remembered for the next new workspace. Written even when
                // the file cannot be: it is a taste, and failing to keep it
                // must not undo the switch.
                let _ = preferences::set_workspace_free(free);
            }
            publish(&window);
        });
}

/// Records which cell, and which part of it, the pointer is over. Returns
/// whether the marks changed.
fn hover(id: &str, x: f32, y: f32) -> bool {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let area = state.area();
        let Some(tab) = active_tab_mut(&mut state) else {
            return false;
        };
        if !tab.is_grid() {
            return false;
        }
        // Over its own cell, or over nothing, there is no target: dropping
        // there leaves everything as it was.
        let over = tab.zone_at(area, x, y).filter(|(block, _)| block != id);
        let (target, edge) = match over {
            Some((block, edge)) => (Some(block), edge),
            None => (None, None),
        };
        let refused = match (&target, edge) {
            (Some(target), Some(edge)) => !tab.can_relocate(id, target, edge, area),
            _ => false,
        };
        let next = Some(Drag {
            block: id.to_string(),
            target,
            edge,
            refused,
        });
        if state.drag == next {
            return false;
        }
        state.drag = next;
        true
    })
}

/// Ends the gesture. On the middle of another cell the two swap; on an edge the
/// dragged block splits that cell. Returns whether the grid changed.
///
/// An edge drop that would leave a cell under the minimum was already shown as
/// refused while the button was held, and changes nothing here.
fn drop_block(id: &str) -> bool {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let area = state.area();
        let Some(drag) = state.drag.take() else {
            return false;
        };
        let Some(target) = drag.target.filter(|_| drag.block == id) else {
            return false;
        };
        let Some(tab) = active_tab_mut(&mut state) else {
            return false;
        };
        let moved = match drag.edge {
            None => tab.swap(id, &target),
            Some(edge) => tab.relocate(id, &target, edge, area),
        };
        if moved {
            state.focused = Some(id.to_string());
        }
        moved
    })
}

/// Switches the active workspace. Returns whether it is free afterwards.
///
/// Nothing closes: a block that finds no cell in the grid gets a workspace of
/// its own, as when opening one that does not fit, but the one the person is
/// looking at stays the active one.
fn toggle_format() -> Option<bool> {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let area = state.area();
        let tab = active_tab_mut(&mut state)?;
        let to_grid = !tab.is_grid();
        let overflow = tab.set_format(to_grid, area);
        for block in overflow {
            adopt(&mut state, block, false);
        }
        Some(!to_grid)
    })
}
