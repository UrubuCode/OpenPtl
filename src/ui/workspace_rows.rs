//! What the workspace tells the interface: the projection of the Rust state
//! into `WorkspaceStore`.
//!
//! The Slint side is a view and owns nothing. In a free tab it receives the
//! stored rectangles; in a grid tab the rectangles are computed here from the
//! tree and the canvas, so the view never knows which format it is drawing.

use std::collections::HashMap;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::workspace_flow::STATE;
use super::workspace_grid::Cell;
use super::workspace_model::{Block, Drag, Workspaces};
use super::{AppWindow, BlockRow, WorkspaceStore, WorkspaceTab};
use crate::lang;

/// Rows of the active tab, in model order.
pub(super) fn rows(state: &Workspaces) -> Vec<BlockRow> {
    let Some(tab) = state.tabs.iter().find(|tab| tab.id == state.active) else {
        return Vec::new();
    };
    // Who has the focus: the one asked for if it is here, else the last of the
    // list - the top of a free stack. In a grid the list order means nothing,
    // so this is only the fallback before anything was clicked.
    let front = state
        .focused
        .as_deref()
        .filter(|id| tab.blocks.iter().any(|block| block.id == *id))
        .or_else(|| tab.blocks.last().map(|block| block.id.as_str()));
    let layout = tab.cells(state.area());
    let cells: HashMap<&str, &Cell> = layout
        .cells
        .iter()
        .map(|cell| (cell.block.as_str(), cell))
        .collect();

    tab.blocks
        .iter()
        .map(|block| {
            let cell = cells.get(block.id.as_str()).copied();
            to_row(
                block,
                cell,
                Some(block.id.as_str()) == front,
                state.drag.as_ref(),
            )
        })
        .collect()
}

fn to_row(block: &Block, cell: Option<&Cell>, active: bool, drag: Option<&Drag>) -> BlockRow {
    let mut row = BlockRow {
        id: block.id.as_str().into(),
        kind: block.kind,
        title: block.title.as_str().into(),
        subtitle: block.subtitle.as_str().into(),
        session: block.session.as_str().into(),
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
        minimized: false,
        maximized: false,
        active,
        grid: false,
        cramped: false,
        dragging: drag.is_some_and(|drag| drag.block == block.id),
        dropping: drag.is_some_and(|drag| drag.target.as_deref() == Some(block.id.as_str())),
    };
    if let Some(free) = &block.free {
        (row.x, row.y) = (free.x, free.y);
        (row.width, row.height) = (free.width, free.height);
        row.minimized = free.minimized;
        row.maximized = free.restore.is_some();
    } else if let Some(cell) = cell {
        row.grid = true;
        row.cramped = cell.cramped;
        (row.x, row.y) = (cell.rect.x as f32, cell.rect.y as f32);
        (row.width, row.height) = (cell.rect.width as f32, cell.rect.height as f32);
    } else {
        // A grid block with no leaf would be an invariant break; keep it
        // out of sight rather than drawn at the origin over another block.
        row.grid = true;
    }
    row
}

/// Replaces the whole projection. Not for the middle of a gesture: swapping the
/// model recreates the elements and the `TouchArea` loses its capture.
pub(super) fn publish(window: &AppWindow) {
    STATE.with(|state| {
        let state = state.borrow();
        let store = window.global::<WorkspaceStore>();

        let tabs: Vec<WorkspaceTab> = state
            .tabs
            .iter()
            .map(|tab| WorkspaceTab {
                id: tab.id.as_str().into(),
                name: tab.name.as_str().into(),
            })
            .collect();
        let grid = state
            .tabs
            .iter()
            .find(|tab| tab.id == state.active)
            .is_some_and(|tab| tab.is_grid());

        store.set_tabs(ModelRc::new(VecModel::from(tabs)));
        store.set_active_tab(state.active.as_str().into());
        store.set_grid_active(grid);
        store.set_hint(
            lang::tr("Connect a profile or open a block to start building this area.").into(),
        );
        store.set_blocks(ModelRc::new(VecModel::from(rows(&state))));
    });
}

/// Rewrites the rows in place, without swapping the model: focus, drag marks
/// and the geometry of a single block change this way, during a gesture.
pub(super) fn update_rows(window: &AppWindow) {
    let model = window.global::<WorkspaceStore>().get_blocks();
    let fresh = STATE.with(|state| rows(&state.borrow()));
    if model.row_count() != fresh.len() {
        publish(window);
        return;
    }
    for (index, row) in fresh.into_iter().enumerate() {
        if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
}
