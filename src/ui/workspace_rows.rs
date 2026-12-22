//! What the workspace tells the interface: the projection of the Rust state
//! into `WorkspaceStore`.
//!
//! The Slint side is a view and owns nothing. In a free tab it receives the
//! stored rectangles; in a grid tab the rectangles are computed here from the
//! tree and the canvas, so the view never knows which format it is drawing.

use std::collections::HashMap;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::workspace_bar;
use super::workspace_flow::STATE;
use super::workspace_model::{Block, Drag, Workspaces};
use super::{AppWindow, BlockRow, WorkspaceStore};
use crate::lang;
use crate::libs::platform::store as platform_store;
use crate::libs::workspace_grid::{Cell, Edge};

/// Rows of the active tab, in model order.
pub(super) fn rows(state: &Workspaces) -> Vec<BlockRow> {
    let Some(tab) = state.tabs.iter().find(|tab| tab.id == state.active) else {
        return Vec::new();
    };
    let front = workspace_bar::front(state, tab);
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
            let mut row = to_row(
                block,
                cell,
                Some(block.id.as_str()) == front,
                state.drag.as_ref(),
            );
            row.lone = tab.blocks.len() == 1;
            row
        })
        .collect()
}

/// The focused block of the open workspace; empty with none.
fn front_id(state: &Workspaces) -> String {
    state
        .tabs
        .iter()
        .find(|tab| tab.id == state.active)
        .and_then(|tab| workspace_bar::front(state, tab))
        .unwrap_or_default()
        .to_string()
}

fn to_row(block: &Block, cell: Option<&Cell>, active: bool, drag: Option<&Drag>) -> BlockRow {
    let drop = drag.filter(|drag| drag.target.as_deref() == Some(block.id.as_str()));
    let mut row = BlockRow {
        id: block.id.as_str().into(),
        kind: block.kind,
        title: block.title.as_str().into(),
        subtitle: block.subtitle.as_str().into(),
        label: super::workspace_names::block_label(block).into(),
        // Filled by `publish`, which reads the platform store once; a gesture
        // must not read a file per pointer move (`update_rows` keeps the old one).
        platform: SharedString::new(),
        session: block.session.as_str().into(),
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
        minimized: false,
        maximized: false,
        active,
        lone: false,
        grid: false,
        cramped: false,
        dragging: drag.is_some_and(|drag| drag.block == block.id),
        dropping: drop.is_some(),
        drop_edge: drop.map_or(0, |drag| edge_code(drag.edge)),
        drop_refused: drop.is_some_and(|drag| drag.refused),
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

/// What `BlockRow.drop-edge` says: 0 is the middle (a swap), then the sides.
fn edge_code(edge: Option<Edge>) -> i32 {
    match edge {
        None => 0,
        Some(Edge::Left) => 1,
        Some(Edge::Right) => 2,
        Some(Edge::Top) => 3,
        Some(Edge::Bottom) => 4,
    }
}

/// Replaces the whole projection. Not for the middle of a gesture: swapping the
/// model recreates the elements and the `TouchArea` loses its capture.
pub(super) fn publish(window: &AppWindow) {
    STATE.with(|state| {
        let state = state.borrow();
        let store = window.global::<WorkspaceStore>();

        let platforms = platform_store::load();
        let (tabs, slots, singles) = workspace_bar::groups(&state, &platforms);
        let grid = state
            .tabs
            .iter()
            .find(|tab| tab.id == state.active)
            .is_some_and(|tab| tab.is_grid());

        store.set_tabs(ModelRc::new(VecModel::from(tabs)));
        store.set_bar_slots(slots);
        store.set_bar_singles(singles);
        store.set_active_tab(state.active.as_str().into());
        store.set_active_block(front_id(&state).into());
        store.set_grid_active(grid);
        store.set_hint(
            lang::tr("Connect a profile or open a block to start building this area.").into(),
        );
        let mut shown = rows(&state);
        fill_platforms(&state, &mut shown, &platforms);
        store.set_blocks(ModelRc::new(VecModel::from(shown)));
    });
}

/// Rewrites the rows in place, without swapping the model: focus, drag marks
/// and the geometry of a single block change this way, during a gesture.
pub(super) fn update_rows(window: &AppWindow) {
    let model = window.global::<WorkspaceStore>().get_blocks();
    // The bar marks the focused block by this id: a plain property, so a click
    // on the canvas moves the mark without swapping the bar's models.
    let focus = STATE.with(|state| front_id(&state.borrow()));
    window
        .global::<WorkspaceStore>()
        .set_active_block(focus.into());
    let fresh = STATE.with(|state| rows(&state.borrow()));
    if model.row_count() != fresh.len() {
        publish(window);
        return;
    }
    for (index, mut row) in fresh.into_iter().enumerate() {
        if let Some(old) = model.row_data(index).filter(|old| old.id == row.id) {
            row.platform = old.platform;
        }
        if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
}

/// Gives each row the platform of its connection.
fn fill_platforms(
    state: &Workspaces,
    rows: &mut [BlockRow],
    platforms: &std::collections::BTreeMap<String, String>,
) {
    let Some(tab) = state.tabs.iter().find(|tab| tab.id == state.active) else {
        return;
    };
    for row in rows {
        let found = tab
            .blocks
            .iter()
            .find(|block| block.id == row.id.as_str())
            .and_then(|block| platforms.get(&block.connection));
        if let Some(platform) = found {
            row.platform = platform.as_str().into();
        }
    }
}

/// Republishes when a platform was discovered after its block opened.
///
/// The platform is found over the open session, a moment after the block and
/// its tab were drawn; without this the tab keeps the generic server icon until
/// something else republishes. Called on every redraw notice, which is as often
/// as terminal output, so it only looks when some visible block still has no
/// platform and at most once every two seconds.
pub(super) fn refresh_platforms(window: &AppWindow) {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    thread_local! {
        static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    let model = window.global::<WorkspaceStore>().get_blocks();
    let waiting: Vec<String> = STATE.with(|state| {
        let state = state.borrow();
        let Some(tab) = state.tabs.iter().find(|tab| tab.id == state.active) else {
            return Vec::new();
        };
        let unknown = |id: &str| {
            model
                .iter()
                .any(|row| row.id.as_str() == id && row.platform.is_empty())
        };
        tab.blocks
            .iter()
            .filter(|block| !block.connection.is_empty() && unknown(&block.id))
            .map(|block| block.connection.clone())
            .collect()
    });
    if waiting.is_empty() {
        return;
    }
    let due = LAST.with(|last| {
        let due = last
            .get()
            .is_none_or(|at| at.elapsed() > Duration::from_secs(2));
        if due {
            last.set(Some(Instant::now()));
        }
        due
    });
    if !due {
        return;
    }
    let known = platform_store::load();
    if waiting
        .iter()
        .any(|connection| known.contains_key(connection))
    {
        publish(window);
    }
}
