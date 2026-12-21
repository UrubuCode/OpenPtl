//! What the tabs are called, and which platform mark they wear.
//!
//! Two rules, kept apart because they answer different questions:
//!
//! - A **block** tab (second bar) is named after its connection. When the same
//!   connection has more blocks in the workspace the later ones carry an
//!   ordinal: `prod`, `prod (2)`, `prod (3)`. The ordinal is an ordinal, not a
//!   count, and it is given when the block joins and kept (`Block::ordinal`),
//!   so a tab never changes its name under the cursor.
//! - A **workspace** tab (title bar) is named after its connection while it
//!   holds exactly one. With more than one *distinct* connection - or none -
//!   it is `Workspace`, and `Workspace (2)` for the second such tab. Nothing
//!   is stored: the name follows the blocks, so it changes when the second
//!   connection joins and when only one is left.
//!
//! `(x)` in the owner's words is read as that ordinal; the open questions are
//! P7 in `docs/plans/2026-12-21-workspace-em-grid.md`.

use std::collections::{BTreeMap, HashSet};

use super::workspace_model::{Block, Tab};
use crate::lang;

/// What a workspace tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TabName {
    pub(super) name: String,
    /// Platform of the connection, when the tab holds exactly one and it is
    /// known. Empty otherwise.
    pub(super) platform: String,
    /// The tab holds exactly one connection.
    pub(super) single: bool,
}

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

/// The distinct connections of a tab. A block with no connection (an AI
/// screen) counts as its own: two of them are not "one connection".
fn connections(tab: &Tab) -> Vec<&Block> {
    let mut seen = HashSet::new();
    tab.blocks
        .iter()
        .filter(|block| {
            let key = if block.connection.is_empty() {
                format!("block:{}", block.id)
            } else {
                block.connection.clone()
            };
            seen.insert(key)
        })
        .collect()
}

/// Names of all tabs, in tab order. `platforms` maps a connection id to the
/// platform discovered for it.
pub(super) fn tab_names(tabs: &[Tab], platforms: &BTreeMap<String, String>) -> Vec<TabName> {
    let mut generic = 0;
    tabs.iter()
        .map(|tab| {
            let held = connections(tab);
            if let [only] = held.as_slice() {
                return TabName {
                    name: base(only).to_string(),
                    platform: platforms.get(&only.connection).cloned().unwrap_or_default(),
                    single: true,
                };
            }
            generic += 1;
            let name = if generic == 1 {
                lang::tr("Workspace")
            } else {
                lang::tr_args("Workspace ({})", &[&generic])
            };
            TabName {
                name,
                platform: String::new(),
                single: false,
            }
        })
        .collect()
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

    fn names(tabs: &[Tab]) -> Vec<String> {
        tab_names(tabs, &BTreeMap::new())
            .into_iter()
            .map(|tab| tab.name)
            .collect()
    }

    #[test]
    fn one_block_is_named_after_its_connection() {
        let tabs = [tab("t", vec![block("b1", "c1", "prod")])];
        assert_eq!(names(&tabs), ["prod"]);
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
        // Still one connection, so the workspace keeps that connection's name.
        assert_eq!(names(&tabs), ["prod"]);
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
    fn two_connections_make_a_workspace_and_the_next_is_numbered() {
        let two = || vec![block("b1", "c1", "prod"), block("b2", "c2", "db")];
        let tabs = [
            tab("a", two()),
            tab("b", vec![block("b3", "c1", "prod")]),
            tab("c", two()),
        ];
        assert_eq!(names(&tabs), ["Workspace", "prod", "Workspace (2)"]);
    }

    #[test]
    fn an_empty_tab_is_a_workspace() {
        assert_eq!(names(&[tab("a", vec![])]), ["Workspace"]);
    }

    #[test]
    fn the_platform_follows_a_single_connection_only() {
        let platforms = BTreeMap::from([("c1".to_string(), "debian".to_string())]);
        let tabs = [
            tab("a", vec![block("b1", "c1", "prod")]),
            tab(
                "b",
                vec![block("b2", "c1", "prod"), block("b3", "c2", "db")],
            ),
        ];
        let shown = tab_names(&tabs, &platforms);
        assert_eq!(shown[0].platform, "debian");
        assert!(shown[0].single);
        assert_eq!(shown[1].platform, "");
        assert!(!shown[1].single);
    }
}
