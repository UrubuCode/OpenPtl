//! Work areas with floating blocks.
//!
//! Each tab is a canvas with its own blocks — terminal, files and editor side
//! by side, draggable and resizable. The geometry lives here and not in the
//! interface: the UI sends offsets and receives positions already contained
//! within the limits, which keeps the containment rule in one place.

use std::cell::RefCell;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::{AppWindow, BlockKind, BlockRow, ConnectionStore, WorkspaceStore, WorkspaceTab};
use crate::backend::Backend;
use crate::lang;

/// Minimum size of a block. Below this the header does not fit and the little
/// window stops being usable.
pub(super) const MIN_WIDTH: f32 = 260.0;
pub(super) const MIN_HEIGHT: f32 = 160.0;

#[derive(Default)]
pub(super) struct Workspaces {
    pub(super) tabs: Vec<Tab>,
    pub(super) active: String,
    /// Block in focus. Kept apart from the drawing order so that focusing does
    /// not need to reorder the list during a gesture.
    pub(super) focused: Option<String>,
    /// Usable size of the canvas, reported by the interface.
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
    pub(super) kind: BlockKind,
    title: String,
    subtitle: String,
    pub(super) session: String,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) minimized: bool,
    /// Previous rectangle, when maximized: without storing it, leaving full
    /// mode would have to invent a size and the block would never go back to
    /// where it was.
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
            // Closing the last area does not create another: the strip goes
            // back to being just the plus, and the next area is born when a
            // block needs it.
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
                // Moving leaves full mode: the block no longer fills the
                // canvas, and keeping the flag would leave the button offering
                // "restore" for a block that is already restored.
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
            // Only marks the focus. Reordering here would swap the model at the
            // exact moment the TouchArea captured the pointer: the element
            // would be recreated and the capture lost, leaving drag and resize
            // with no effect.
            STATE.with(|state| state.borrow_mut().focused = Some(id.to_string()));
            refresh_focus(&window);
        });

    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_block_settled(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // The gesture is over: now the block can actually be brought to the
        // front, which in Slint means moving it to the end of the model, since
        // drawing follows that order.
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

    // Detaching removes the block from the canvas and opens the window: Slint
    // does not reparent a live component, so it is destroy here and create
    // there. Nothing is lost because the session lives in Rust.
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
            // In the workspace a loose terminal is not opened: a saved
            // connection is chosen, and the blocks are born from it.
            if let Some(window) = handle.upgrade() {
                window.global::<ConnectionStore>().set_picker_open(true);
            }
        });
}

/// Changes a block and updates only the matching row of the model.
///
/// Swapping the whole model on every event destroyed and recreated the
/// `BlockFrame`s, and with them the `TouchArea` that was driving the gesture —
/// which is what made dragging and resizing a block practically impossible.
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

/// Reads the workspace, for a sibling flow that needs to know what is on
/// screen without owning the thread-local.
pub(super) fn with_workspaces<R>(read: impl FnOnce(&Workspaces) -> R) -> R {
    STATE.with(|state| read(&state.borrow()))
}

pub(super) fn active_tab_mut(state: &mut Workspaces) -> Option<&mut Tab> {
    let active = state.active.clone();
    state.tabs.iter_mut().find(|tab| tab.id == active)
}
fn new_tab(state: &mut Workspaces) -> Tab {
    let id = next_id(state, "tab");
    let name = lang::tr_args("Area {}", &[&(state.tabs.len() + 1)]);
    Tab {
        id,
        name,
        blocks: Vec::new(),
    }
}

/// Creates the terminal block of a freshly opened session.
///
/// Called by `session_flow` when the connection comes up. Without this the
/// session existed in Rust, the connections tab said "connected", and the
/// workspace stayed empty -- which was exactly the reported symptom.
///
/// Guarantees a tab: in a workspace with no tabs the block would have nowhere
/// to live.
pub fn open_session_block(window: &AppWindow, session_id: &str, label: &str, kind: BlockKind) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();

        if state.tabs.is_empty() {
            let tab = new_tab(&mut state);
            state.active = tab.id.clone();
            state.tabs.push(tab);
        }

        let id = next_id(&mut state, "block");
        // Cascade from the corner: blocks stacked at exactly the same point
        // look like one, and the user does not notice that they opened the
        // second session.
        let count = active_tab_mut(&mut state)
            .map(|tab| tab.blocks.len())
            .unwrap_or(0) as f32;
        let offset = (count % 6.0) * 28.0;

        let block = Block {
            id: id.clone(),
            kind,
            title: label.to_string(),
            // No subtitle: the coloured dot in the bar already says the type,
            // and the text competed with the title for the same narrow line.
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
        window.global::<WorkspaceStore>().set_hint(
            lang::tr("Connect a profile or open a block to start building this area.").into(),
        );
        window
            .global::<WorkspaceStore>()
            .set_blocks(ModelRc::new(VecModel::from(blocks)));
    });
}

/// Converts a block to the row the interface draws. The block on top of the
/// stack is the one in focus.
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
    }
}

/// Updates only the focus mark of the rows, without swapping the model.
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

/// Keeps the block inside the canvas.
///
/// The size is adjusted before the position: a block larger than the area has
/// to shrink, otherwise pushing it inside would only hide the other end. A
/// canvas not yet measured leaves the block alone.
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

/// The interface reports the canvas size; blocks that ended up outside come back.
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
