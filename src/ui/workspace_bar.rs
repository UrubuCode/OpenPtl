//! The workspaces' bar: what the title bar shows for each workspace, and what
//! its clicks do.
//!
//! Each workspace is a group: a header, then one tab per block. A workspace of
//! exactly one block is the exception: it is that block's single tab. Rust projects
//! the groups, so the view stays a view. A folded group is published with no
//! blocks - the Slint side then needs no condition to fold - and `bar-slots`
//! says how many tabs the bar holds, which is what its width rule divides by.
//!
//! The block clicks come as (workspace, block) pairs. They could be a
//! `tab-selected` followed by a `block-raised`, but the first swaps the very
//! model the second reads its arguments from; one callback does both in order.

use std::collections::BTreeMap;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::workspace_flow::{publish, STATE};
use super::workspace_model::{Tab, Workspaces};
use super::workspace_names;
use super::{AppWindow, BarBlock, BlockKind, WorkspaceStore, WorkspaceTab};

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

/// The groups of the bar, in workspace order, how many tabs they make, and how
/// many of those groups are a workspace of one block.
///
/// A workspace of exactly one block is that block: one tab, named after the
/// connection, no header and no block tab beside it. It counts as one slot -
/// the width the header would have taken - and is never folded, because there
/// is nothing in it to hide.
pub(super) fn groups(
    state: &Workspaces,
    platforms: &BTreeMap<String, String>,
) -> (Vec<WorkspaceTab>, i32, i32) {
    let platform_of = |connection: &str| -> SharedString {
        platforms
            .get(connection)
            .map(|platform| platform.as_str().into())
            .unwrap_or_default()
    };
    let mut slots = 0;
    let mut singles = 0;
    let tabs = state
        .tabs
        .iter()
        .map(|tab| {
            if let [block] = tab.blocks.as_slice() {
                slots += 1;
                singles += 1;
                return WorkspaceTab {
                    id: tab.id.as_str().into(),
                    name: workspace_names::block_label(block).into(),
                    collapsed: false,
                    blocks: ModelRc::new(VecModel::from(Vec::new())),
                    single: true,
                    single_id: block.id.as_str().into(),
                    single_kind: block.kind,
                    single_platform: platform_of(&block.connection),
                };
            }
            let blocks: Vec<BarBlock> = if tab.collapsed {
                Vec::new()
            } else {
                tab.blocks
                    .iter()
                    .map(|block| BarBlock {
                        id: block.id.as_str().into(),
                        kind: block.kind,
                        label: workspace_names::block_label(block).into(),
                        platform: platform_of(&block.connection),
                    })
                    .collect()
            };
            slots += 1 + i32::try_from(blocks.len()).unwrap_or(0);
            WorkspaceTab {
                id: tab.id.as_str().into(),
                name: workspace_names::workspace_name(tab).into(),
                collapsed: tab.collapsed,
                blocks: ModelRc::new(VecModel::from(blocks)),
                single: false,
                single_id: SharedString::new(),
                single_kind: BlockKind::Terminal,
                single_platform: SharedString::new(),
            }
        })
        .collect();
    (tabs, slots, singles)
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

    // The detach button of a one-block workspace's tab. Same door as the
    // block's own bar used: make the workspace the open one, then let the
    // handler the canvas uses take the block out.
    let handle = window.as_weak();
    store.on_bar_block_detached(move |tab, block| {
        if let Some(window) = handle.upgrade() {
            open(&window, &tab);
            window
                .global::<WorkspaceStore>()
                .invoke_block_detached(block);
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
        let (tabs, slots, _) = groups(&state(), &BTreeMap::new());
        assert_eq!(tabs.len(), 2);
        assert_eq!(slots, 6);
    }

    #[test]
    fn a_folded_group_is_the_header_alone() {
        let mut state = state();
        state.tabs[0].collapsed = true;
        let (tabs, slots, _) = groups(&state, &BTreeMap::new());
        assert_eq!(slots, 4);
        assert!(tabs[0].collapsed);
        assert_eq!(slint::Model::row_count(&tabs[0].blocks), 0);
        // Folding hides tabs, not blocks: the workspace still holds them.
        assert_eq!(state.tabs[0].blocks.len(), 2);
    }

    #[test]
    fn a_workspace_of_one_block_is_that_blocks_single_tab() {
        let mut state = state();
        state.tabs[1].blocks.truncate(1);
        let (tabs, slots, singles) = groups(&state, &BTreeMap::new());
        assert!(!tabs[0].single);
        assert!(tabs[1].single);
        // One slot, and no block tab beside it.
        assert_eq!(slint::Model::row_count(&tabs[1].blocks), 0);
        assert_eq!((slots, singles), (4, 1));
        assert_eq!(tabs[1].single_id.as_str(), "b20");
        // Named after the connection, never "Workspace".
        assert_eq!(tabs[1].name.as_str(), "u@h");
    }

    #[test]
    fn a_folded_workspace_of_one_block_is_not_folded() {
        let mut state = state();
        state.tabs[0].blocks.truncate(1);
        state.tabs[0].collapsed = true;
        let (tabs, _, _) = groups(&state, &BTreeMap::new());
        assert!(tabs[0].single);
        assert!(!tabs[0].collapsed);
    }

    #[test]
    fn a_second_block_gives_the_header_back() {
        let state = state();
        let (tabs, _, singles) = groups(&state, &BTreeMap::new());
        assert!(!tabs[0].single);
        assert_eq!(tabs[0].name.as_str(), "Workspace");
        assert_eq!(singles, 0);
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
