//! Ending a session when the last view of it goes away.
//!
//! A session is not a block. An editor block shares the files block's session, and a
//! combined block is one session with two views, so closing one view must not
//! cut a connection another view is still drawing. The count is therefore taken
//! over what is left on screen: every block of every workspace tab, plus the
//! detached window of that session. Only when nothing references it does the
//! authenticated connection, its shell, SFTP channel and tunnels go.

use std::collections::HashSet;

use super::workspace_model::Workspaces;
use super::{AppWindow, BlockKind};
use crate::backend::Backend;

/// The sessions that lose their last view once `released` blocks are gone.
///
/// `released` must already be out of `state`. An AI connection is skipped: its
/// own watcher in `agent_blocks` cuts it. `detached` says whether a window of
/// its own still shows that session.
pub(super) fn to_retire(
    state: &Workspaces,
    released: &[(String, BlockKind)],
    detached: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (session, kind) in released {
        if session.is_empty() || matches!(kind, BlockKind::Agent) {
            continue;
        }
        if !seen.insert(session.clone()) {
            continue;
        }
        if state.references(session) == 0 && !detached(session) {
            out.push(session.clone());
        }
    }
    out
}

/// Closes the sessions nothing shows any more and drops what the interface
/// kept for them: listing, terminal surface and picture.
pub(super) fn retire(window: &AppWindow, backend: &Backend, released: &[(String, BlockKind)]) {
    let ids = super::workspace_flow::with_workspaces(|state| {
        to_retire(state, released, |session| {
            // The editor's own window shows a file of its session too.
            super::detach_flow::is_open(session) || super::editor_flow::window_holds(session)
        })
    });
    for id in ids {
        backend.session_close(&id);
        super::files_state::forget(window, &id);
        super::terminal_surface_flow::forget(&id);
    }
    super::session_flow::refresh_rows(window, backend);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::workspace_model::{Block, Tab};

    fn block(id: &str, kind: BlockKind, session: &str) -> Block {
        Block::new(id.into(), kind, "t", session, "c")
    }

    fn with_blocks(blocks: Vec<Block>) -> Workspaces {
        let mut tab = Tab::new("tab-1".into(), false);
        for block in blocks {
            tab.add(block, (1000, 800)).ok();
        }
        let mut state = Workspaces::default();
        state.tabs.push(tab);
        state
    }

    fn released(session: &str, kind: BlockKind) -> Vec<(String, BlockKind)> {
        vec![(session.to_string(), kind)]
    }

    #[test]
    fn the_last_view_retires_the_session() {
        let state = with_blocks(vec![]);
        let out = to_retire(&state, &released("s1", BlockKind::Terminal), |_| false);
        assert_eq!(out, vec!["s1".to_string()]);
    }

    #[test]
    fn an_editor_keeps_the_session_of_the_files_block_alive() {
        // The files block was closed; the editor of the same session stays.
        let state = with_blocks(vec![block("b2", BlockKind::Editor, "s1")]);
        let out = to_retire(&state, &released("s1", BlockKind::Files), |_| false);
        assert!(out.is_empty());
    }

    #[test]
    fn another_view_of_the_same_session_keeps_it() {
        let state = with_blocks(vec![block("b2", BlockKind::Terminal, "s1")]);
        let out = to_retire(&state, &released("s1", BlockKind::Files), |_| false);
        assert!(out.is_empty());
    }

    #[test]
    fn a_detached_window_keeps_it() {
        let state = with_blocks(vec![]);
        let out = to_retire(&state, &released("s1", BlockKind::Editor), |id| id == "s1");
        assert!(out.is_empty());
    }

    #[test]
    fn closing_a_tab_retires_each_session_once() {
        let state = with_blocks(vec![block("b9", BlockKind::Terminal, "other")]);
        let both = vec![
            ("s1".to_string(), BlockKind::Terminal),
            ("s1".to_string(), BlockKind::Editor),
            ("other".to_string(), BlockKind::Files),
        ];
        assert_eq!(to_retire(&state, &both, |_| false), vec!["s1".to_string()]);
    }

    #[test]
    fn an_ai_connection_is_left_to_its_own_watcher() {
        let state = with_blocks(vec![]);
        assert!(to_retire(&state, &released("a1", BlockKind::Agent), |_| false).is_empty());
    }
}
