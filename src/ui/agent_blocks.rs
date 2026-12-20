//! The block of each AI connection, in the workspace or in its own window.
//!
//! One rule: a connection with no block is cut. Closing the block, the tab or
//! the window all come to the same thing, and an AI is never connected out of
//! the user's sight.

use std::collections::HashSet;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::workspace_flow::{open_session_block, publish, STATE};
use super::{detach_flow, session_flow};
use super::{AgentScreenRow, AgentStore, AppWindow, BlockKind, Section, ShellStore};
use crate::backend::{AgentScreen, Backend};

/// Connections that already got a block.
#[derive(Default)]
pub struct Shown(HashSet<String>);

pub fn sync(window: &AppWindow, backend: &Backend, shown: &mut Shown) {
    let mut screens = backend.agent_screens();
    // The vault locked or another connection took its place: the screen no longer exists.
    let gone = |id: &String| !screens.iter().any(|screen| screen.id == *id);
    let lost: Vec<String> = shown.0.iter().filter(|id| gone(id)).cloned().collect();
    for id in &lost {
        shown.0.remove(id);
        detach_flow::close(id);
    }
    if !lost.is_empty() {
        remove_blocks(&lost);
        publish(window);
    }

    screens.retain(|screen| {
        if !shown.0.contains(&screen.id) {
            open_session_block(window, &screen.id, &screen.title, BlockKind::Agent);
            let shell = window.global::<ShellStore>();
            shell.set_section(Section::Workspace);
            shown.0.insert(screen.id.clone());
            return true;
        }
        let visible = has_block(&screen.id) || detach_flow::is_open(&screen.id);
        if !visible {
            shown.0.remove(&screen.id);
            backend.agent_screen_close(&screen.id);
        }
        visible
    });
    draw(window, backend, &screens);
    detach_flow::refresh(window, backend);
}

/// Did any connection lose its block since the last check?
pub fn closed_by_user(shown: &Shown) -> bool {
    let mut known = shown.0.iter();
    known.any(|id| !has_block(id) && !detach_flow::is_open(id))
}

/// Swaps only the content when the screens are the same: a new model would
/// recreate the elements on every piece of output.
fn draw(window: &AppWindow, backend: &Backend, screens: &[AgentScreen]) {
    let rows = screens.iter().map(|screen| AgentScreenRow {
        session: screen.id.as_str().into(),
        lines: ModelRc::new(VecModel::from_iter(
            backend
                .terminal_rows(&screen.id)
                .into_iter()
                .map(session_flow::to_term_line),
        )),
    });
    let rows: Vec<AgentScreenRow> = rows.collect();
    let store = window.global::<AgentStore>();
    let current = store.get_screens();
    let same = current.row_count() == rows.len()
        && current
            .iter()
            .zip(&rows)
            .all(|(a, b)| a.session == b.session);
    if !same {
        store.set_screens(ModelRc::new(VecModel::from(rows)));
        return;
    }
    for (index, row) in rows.into_iter().enumerate() {
        current.set_row_data(index, row);
    }
}

fn has_block(id: &str) -> bool {
    STATE.with(|state| {
        let state = state.borrow();
        let mut blocks = state.tabs.iter().flat_map(|tab| &tab.blocks);
        blocks.any(|block| block.session == id)
    })
}

fn remove_blocks(ids: &[String]) {
    STATE.with(|state| {
        for tab in &mut state.borrow_mut().tabs {
            tab.blocks.retain(|block| !ids.contains(&block.session));
        }
    });
}
