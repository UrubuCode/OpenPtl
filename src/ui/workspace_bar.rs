//! The workspaces' bar: what the title bar shows for each workspace, and what
//! its clicks do.
//!
//! Each workspace is a group: a header, then one tab per block. Rust projects
//! the groups, so the view stays a view. A folded group is published with no
//! blocks - the Slint side then needs no condition to fold - and `bar-slots`
//! says how many tabs the bar holds, which is what its width rule divides by.
//!
//! The block clicks come as (workspace, block) pairs. They could be a
//! `tab-selected` followed by a `block-raised`, but the first swaps the very
//! model the second reads its arguments from; one callback does both in order.

use std::collections::BTreeMap;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::workspace_flow::{publish, STATE};
use super::workspace_model::{Tab, Workspaces};
use super::workspace_names;
use super::{AppWindow, BarBlock, WorkspaceStore, WorkspaceTab};

/// The block of `tab` that has the keyboard: the one asked for if it is there,
/// else the last of the list (the top of a free stack). In a grid the list
/// order means nothing, so that is only the fallback before anything was clicked.
pub(super) fn front<'a>(state: &'a Workspaces, tab: &'a Tab) -> Option<&'a str> {
    state
        .focused
        .as_deref()
        .filter(|id| tab.blocks.iter().any(|block| block.id == *id))
        .or_else(|| tab.blocks.last().map(|block| block.id.as_str()))
}

/// The groups of the bar, in workspace order, and how many tabs they make.
pub(super) fn groups(
    state: &Workspaces,
    platforms: &BTreeMap<String, String>,
) -> (Vec<WorkspaceTab>, i32) {
    let mut slots = 0;
    let tabs = state
        .tabs
        .iter()
        .map(|tab| {
            let blocks: Vec<BarBlock> = if tab.collapsed {
                Vec::new()
            } else {
                tab.blocks
                    .iter()
                    .map(|block| BarBlock {
                        id: block.id.as_str().into(),
                        kind: block.kind,
                        label: workspace_names::block_label(block).into(),
                        platform: platforms
                            .get(&block.connection)
                            .map(|platform| platform.as_str().into())
                            .unwrap_or_default(),
                    })
                    .collect()
            };
            slots += 1 + i32::try_from(blocks.len()).unwrap_or(0);
            WorkspaceTab {
                id: tab.id.as_str().into(),
                name: workspace_names::workspace_name(tab).into(),
                collapsed: tab.collapsed,
                blocks: ModelRc::new(VecModel::from(blocks)),
            }
        })
        .collect();
    (tabs, slots)
}

pub(super) fn bind(window: &AppWindow) {
    let store = window.global::<WorkspaceStore>();

    let handle = window.as_weak();
    store.on_tab_collapse_toggled(move |id| {
        if let Some(window) = handle.upgrade() {
            STATE.with(|state| {
                if let Some(tab) = state
                    .borrow_mut()
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == id.as_str())
                {
                    tab.collapsed = !tab.collapsed;
                }
            });
            publish(&window);
        }
    });

    let handle = window.as_weak();
    store.on_bar_block_selected(move |tab, block| {
        if let Some(window) = handle.upgrade() {
            STATE.with(|state| {
                let mut state = state.borrow_mut();
                state.active = tab.to_string();
                state.focused = Some(block.to_string());
            });
            publish(&window);
            // A free block comes to the front, as it does when its bar is clicked.
            window.global::<WorkspaceStore>().invoke_block_settled();
        }
    });

    // Closing goes through the handler the canvas uses, which asks about an
    // editor's unsaved work and releases the session. The workspace is made
    // the open one first, because that handler acts on the open workspace.
    let handle = window.as_weak();
    store.on_bar_block_closed(move |tab, block| {
        if let Some(window) = handle.upgrade() {
            open(&window, &tab);
            window.global::<WorkspaceStore>().invoke_block_closed(block);
        }
    });

    let handle = window.as_weak();
    store.on_bar_block_added(move |tab| {
        if let Some(window) = handle.upgrade() {
            open(&window, &tab);
            window
                .global::<WorkspaceStore>()
                .invoke_block_open_connection();
        }
    });
}

/// Makes `tab` the open workspace, unfolded: a block is about to land in it.
fn open(window: &AppWindow, tab: &str) {
    let changed = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let switched = state.active != tab;
        state.active = tab.to_string();
        let unfolded = state
            .tabs
            .iter_mut()
            .find(|t| t.id == tab)
            .is_some_and(|t| std::mem::replace(&mut t.collapsed, false));
        switched || unfolded
    });
    if changed {
        publish(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::workspace_model::Block;
    use crate::ui::BlockKind;

    fn state() -> Workspaces {
        let mut state = Workspaces::default();
        for number in 1..=2 {
            let mut tab = Tab::new(format!("t{number}"), false);
            tab.number = number;
            for index in 0..2 {
                let id = format!("b{number}{index}");
                let block = Block::new(id.clone(), BlockKind::Terminal, "u@h", &id, "c1");
                assert!(tab.add(block, (1280, 720)).is_ok());
            }
            state.tabs.push(tab);
        }
        state.active = "t1".into();
        state
    }

    #[test]
    fn every_workspace_counts_itself_and_its_blocks() {
        let (tabs, slots) = groups(&state(), &BTreeMap::new());
        assert_eq!(tabs.len(), 2);
        assert_eq!(slots, 6);
    }

    #[test]
    fn a_folded_group_is_the_header_alone() {
        let mut state = state();
        state.tabs[0].collapsed = true;
        let (tabs, slots) = groups(&state, &BTreeMap::new());
        assert_eq!(slots, 4);
        assert!(tabs[0].collapsed);
        assert_eq!(slint::Model::row_count(&tabs[0].blocks), 0);
        // Folding hides tabs, not blocks: the workspace still holds them.
        assert_eq!(state.tabs[0].blocks.len(), 2);
    }

    #[test]
    fn the_front_is_the_focused_block_or_the_last() {
        let mut state = state();
        assert_eq!(front(&state, &state.tabs[0]), Some("b11"));
        state.focused = Some("b10".into());
        assert_eq!(front(&state, &state.tabs[0]), Some("b10"));
        // A focus in another workspace does not leak into this one.
        assert_eq!(front(&state, &state.tabs[1]), Some("b21"));
    }
}
