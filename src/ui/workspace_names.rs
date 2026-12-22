//! What the tabs are called.
//!
//! - A **block** tab (inside its workspace's group on the title bar) is named
//!   after its connection. When the same connection has more blocks in the
//!   workspace the later ones carry an ordinal: `prod`, `prod (2)`,
//!   `prod (3)`. The ordinal is an ordinal, not a count, and it is given when
//!   the block joins and kept (`Block::ordinal`), so a tab never changes its
//!   name under the cursor.
//! - A **workspace** with two or more blocks is `Workspace`, `Workspace (2)`,
//!   `Workspace (3)`: the number is given when the workspace is created and
//!   kept. The group lists its blocks beside the header, so a name from them
//!   would only repeat the first tab.
//! - A workspace of **exactly one block** has no header to name: the bar shows
//!   that block's single tab (`workspace_bar::groups`), carrying the block's
//!   own label. This module never names it; `workspace_name` is the header's
//!   and a lone block has none. Nothing is stored, so the second block's
//!   arrival brings the `Workspace` header back by itself.
//!
//! `(x)` in the owner's words is read as that ordinal; the open questions are
//! P7 in `docs/plans/2026-12-21-workspace-em-grid.md`.

use super::workspace_model::{Block, Tab};
use crate::lang;

/// The text a block is known by, before any ordinal.
pub(super) fn base(block: &Block) -> &str {
    if block.name.is_empty() {
        &block.title
    } else {
        &block.name
    }
}

/// The ordinal a block joining `blocks` gets: one past the highest of the
/// blocks already there under the same name.
pub(super) fn next_ordinal(blocks: &[Block], joining: &Block) -> u32 {
    let name = base(joining);
    blocks
        .iter()
        .filter(|block| base(block) == name)
        .map(|block| block.ordinal)
        .max()
        .map_or(1, |highest| highest + 1)
}

/// The name on a block's tab: `prod`, or `prod (2)` for the second of them.
pub(super) fn block_label(block: &Block) -> String {
    if block.ordinal > 1 {
        format!("{} ({})", base(block), block.ordinal)
    } else {
        base(block).to_string()
    }
}

/// The name of a workspace's header.
pub(super) fn workspace_name(tab: &Tab) -> String {
    if tab.number <= 1 {
        lang::tr("Workspace")
    } else {
        lang::tr_args("Workspace ({})", &[&tab.number])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::BlockKind;

    fn block(id: &str, connection: &str, name: &str) -> Block {
        Block::new(id.into(), BlockKind::Terminal, "user@host", id, connection).named(name)
    }

    fn tab(id: &str, blocks: Vec<Block>) -> Tab {
        let mut tab = Tab::new(id.into(), false);
        for block in blocks {
            assert!(tab.add(block, (1280, 720)).is_ok());
        }
        tab
    }

    #[test]
    fn one_block_is_named_after_its_connection() {
        let tabs = [tab("t", vec![block("b1", "c1", "prod")])];
        assert_eq!(block_label(&tabs[0].blocks[0]), "prod");
    }

    #[test]
    fn two_blocks_of_one_connection_number_the_later_one() {
        let tabs = [tab(
            "t",
            vec![block("b1", "c1", "prod"), block("b2", "c1", "prod")],
        )];
        let labels: Vec<_> = tabs[0].blocks.iter().map(block_label).collect();
        assert_eq!(labels, ["prod", "prod (2)"]);
    }

    #[test]
    fn the_ordinal_stays_when_the_first_one_closes() {
        let mut tab = tab(
            "t",
            vec![block("b1", "c1", "prod"), block("b2", "c1", "prod")],
        );
        tab.remove("b1");
        assert_eq!(block_label(&tab.blocks[0]), "prod (2)");
        assert!(tab.add(block("b3", "c1", "prod"), (1280, 720)).is_ok());
        assert_eq!(block_label(&tab.blocks[1]), "prod (3)");
    }

    #[test]
    fn a_workspace_keeps_the_number_it_was_born_with() {
        let mut first = tab("a", vec![block("b1", "c1", "prod")]);
        let mut third = tab("c", vec![block("b2", "c2", "db")]);
        first.number = 1;
        third.number = 3;
        assert_eq!(workspace_name(&first), "Workspace");
        assert_eq!(workspace_name(&third), "Workspace (3)");
        // What it holds never renames it.
        assert!(third.add(block("b3", "c3", "cache"), (1280, 720)).is_ok());
        assert_eq!(workspace_name(&third), "Workspace (3)");
    }
}
