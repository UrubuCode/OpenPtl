//! Workspaces: tabs, the life cycle of their blocks, and the thread-local state.
//!
//! A tab is a split grid by default or a free canvas (`workspace_model`). What
//! each format does with a block lives next to it: `workspace_free` moves and
//! resizes, `workspace_grid_flow` drags between cells and switches format,
//! `workspace_rows` projects the state into the interface.

use std::cell::RefCell;
use std::sync::Arc;

use slint::ComponentHandle;

pub(super) use super::workspace_model::{Block, Tab, Workspaces};
pub(super) use super::workspace_rows::publish;
use super::workspace_rows::update_rows;
use super::{AppWindow, BlockKind, ConnectionStore, WorkspaceStore};
use crate::backend::Backend;
use crate::libs::preferences;

thread_local! {
    pub(in crate::ui) static STATE: RefCell<Workspaces> = RefCell::new(Workspaces::default());
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_tabs(window, Arc::clone(&backend));
    bind_blocks(window, backend);
    bind_canvas(window);
    super::workspace_actions::bind(window);
    super::workspace_bar::bind(window);
    super::workspace_free::bind(window);
    super::workspace_grid_flow::bind(window);

    publish(window);
}

fn bind_tabs(window: &AppWindow, backend: Arc<Backend>) {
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
                STATE.with(|state| {
                    let mut state = state.borrow_mut();
                    state.active = id.to_string();
                    // Opening a workspace unfolds its group: the click that
                    // chose it is also the one that asks to see it.
                    if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.id == id.as_str()) {
                        tab.collapsed = false;
                    }
                });
                publish(&window);
            }
        });

    let handle = window.as_weak();
    let facade = backend;
    window.global::<WorkspaceStore>().on_tab_closed(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // An editor with unsaved work inside this tab asks first. Closing a
        // block already does this; closing the whole tab reached the same
        // editor by another door and threw the edits away in silence.
        let editor_in_tab = STATE.with(|state| {
            let state = state.borrow();
            state
                .tabs
                .iter()
                .find(|tab| tab.id == id.as_str())
                .map(|tab| {
                    tab.blocks
                        .iter()
                        .filter(|block| matches!(block.kind, super::BlockKind::Editor))
                        .map(|block| block.id.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        });
        if editor_in_tab
            .iter()
            .any(|block| super::editor_flow::guard_close(&window, block))
        {
            return;
        }

        let released = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let released: Vec<_> = state
                .tabs
                .iter()
                .filter(|tab| tab.id == id.as_str())
                .flat_map(|tab| &tab.blocks)
                .map(|block| (block.session.clone(), block.kind))
                .collect();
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
            (released, state.tabs.is_empty())
        });
        let (released, empty) = released;
        publish(&window);
        super::session_release::retire(&window, &facade, &released);
        // Nothing left to look at: an empty workspace is a blank screen with
        // an invitation, and the person who just closed their last one wants
        // the list of connections, not an empty room.
        if empty {
            window
                .global::<super::ShellStore>()
                .set_section(super::Section::Home);
        }
    });
}

fn bind_blocks(window: &AppWindow, backend: Arc<Backend>) {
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
            update_rows(&window);
        });

    let handle = window.as_weak();
    window.global::<WorkspaceStore>().on_block_settled(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // The gesture is over: now a free block can actually be brought to the
        // front, which in Slint means moving it to the end of the model, since
        // drawing follows that order. A grid has no front: nothing overlaps.
        let reordered = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let focused = state.focused.clone()?;
            let tab = active_tab_mut(&mut state).filter(|tab| !tab.is_grid())?;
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
    let facade = Arc::clone(&backend);
    window
        .global::<WorkspaceStore>()
        .on_block_closed(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            // An editor block with unsaved edits asks before it goes.
            if super::editor_flow::guard_close(&window, id.as_str()) {
                return;
            }
            let (released, empty) = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let released = active_tab_mut(&mut state)
                    .and_then(|tab| tab.remove(id.as_str()))
                    .map(|block| (block.session, block.kind));
                // The last block of a workspace takes the workspace with it:
                // an empty one is a blank screen with an invitation, and
                // nobody closed a block in order to land there.
                let drained = active_tab_mut(&mut state).is_some_and(|tab| tab.blocks.is_empty());
                if drained {
                    let active = state.active.clone();
                    state.tabs.retain(|tab| tab.id != active);
                    state.active = state
                        .tabs
                        .first()
                        .map(|tab| tab.id.clone())
                        .unwrap_or_default();
                }
                (released, state.tabs.is_empty())
            });
            publish(&window);
            if let Some(released) = released {
                super::session_release::retire(&window, &facade, &[released]);
            }
            if empty {
                window
                    .global::<super::ShellStore>()
                    .set_section(super::Section::Home);
            }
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
                let block = active_tab_mut(&mut state)?.remove(id.as_str())?;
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

/// The saved name of a connection, which names its tabs. Empty when it is gone
/// from the vault: the tab then falls back to the block's own title.
pub(super) fn connection_name(backend: &Backend, id: &str) -> String {
    backend
        .connection(id)
        .map(|profile| profile.name)
        .unwrap_or_default()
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

/// A new empty tab in the format the person last chose: the grid until they
/// pick the free canvas once, and then that, until they change it back.
///
/// Each tab then keeps its own format in `Tab::format` for as long as the app
/// runs. Workspaces are memory-only, so that per-workspace choice is lost on
/// exit; only the *next new* default survives, in `preferences.json`. Keeping
/// a workspace's own format across runs belongs to saving workspaces (step 5).
fn new_tab(state: &mut Workspaces) -> Tab {
    let id = state.next_id("tab");
    // Its number is kept; the bar shows what it holds beside the header.
    let mut tab = Tab::new(id, !preferences::load().workspace_free);
    tab.number = state.next_tab_number();
    tab
}

/// Gives a block that found no cell a workspace of its own. Never drops it: an
/// AI connection with no block is cut by `agent_blocks`, so the block must end
/// up somewhere that is drawn.
pub(super) fn adopt(state: &mut Workspaces, block: Block, activate: bool) {
    let area = state.area();
    let mut tab = new_tab(state);
    let id = tab.id.clone();
    // A tab with nothing in it takes any block: the first one fills the area,
    // and a free tab has no limit.
    if let Err(block) = tab.add(block, area) {
        let block = *block;
        // Unreachable by construction. Say so loudly in development, and keep
        // the block in the tab's list anyway rather than losing the session.
        debug_assert!(false, "an empty tab refused a block");
        tab.blocks.push(block);
    }
    state.tabs.push(tab);
    if activate {
        state.active = id;
    }
}

/// Creates the block of a freshly opened session.
///
/// Called by `session_flow` when the connection comes up. Without this the
/// session existed in Rust, the connections tab said "connected", and the
/// workspace stayed empty -- which was exactly the reported symptom.
///
/// Guarantees a tab: in a workspace with no tabs the block would have nowhere
/// to live. If the active grid has no room, the block opens in a new workspace
/// and that one is shown.
pub fn open_session_block(
    window: &AppWindow,
    session_id: &str,
    label: &str,
    connection: &str,
    name: &str,
    kind: BlockKind,
) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();

        // One block at a time on a phone, so each has a workspace of its own
        // and the list of workspaces is the list of what is open.
        if state.tabs.is_empty() || cfg!(phone) {
            let tab = new_tab(&mut state);
            state.active = tab.id.clone();
            state.tabs.push(tab);
        }

        let id = state.next_id("block");
        let block = Block::new(id.clone(), kind, label, session_id, connection).named(name);
        let area = state.area();

        let refused = active_tab_mut(&mut state)
            .and_then(|tab| tab.add(block, area).err())
            .map(|block| *block);
        if let Some(block) = refused {
            adopt(&mut state, block, true);
        }
        state.focused = Some(id);
    });

    publish(window);
}

/// The interface reports the canvas size; free blocks that ended up outside
/// come back, and a grid is laid out again from the new size.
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
                for free in tab
                    .blocks
                    .iter_mut()
                    .filter_map(|block| block.free.as_mut())
                {
                    super::workspace_free::contain(free, canvas);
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
