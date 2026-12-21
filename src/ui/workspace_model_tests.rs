//! Tests of the tab model: what a grid tab does with blocks, and what
//! switching format keeps.

use super::*;
use crate::libs::workspace_grid::Edge;
use crate::ui::workspace_rows::rows;

const AREA: (i32, i32) = (1600, 900);

fn block(id: &str) -> Block {
    Block::new(
        id.into(),
        BlockKind::Terminal,
        id,
        &format!("s-{id}"),
        "conn",
    )
}

fn grid_tab(count: usize) -> Tab {
    let mut tab = Tab::new("t".into(), true);
    for index in 0..count {
        assert!(tab.add(block(&format!("b{index}")), AREA).is_ok());
    }
    tab
}

fn state_with(tab: Tab) -> Workspaces {
    Workspaces {
        active: tab.id.clone(),
        tabs: vec![tab],
        canvas: (AREA.0 as f32, AREA.1 as f32),
        ..Workspaces::default()
    }
}

#[test]
fn a_grid_block_has_no_coordinates_and_a_free_one_has() {
    let grid = grid_tab(2);
    assert!(grid.blocks.iter().all(|b| b.free.is_none()));

    let mut free = Tab::new("f".into(), false);
    assert!(free.add(block("a"), AREA).is_ok());
    assert!(free.blocks[0].free.is_some());
}

#[test]
fn every_block_of_a_grid_has_a_cell_and_the_cells_tile_the_area() {
    for count in 1..=8 {
        let tab = grid_tab(count);
        let layout = tab.cells(AREA);
        assert_eq!(layout.cells.len(), count);
        let covered: i64 = layout
            .cells
            .iter()
            .map(|c| c.rect.width as i64 * c.rect.height as i64)
            .sum();
        assert_eq!(covered, AREA.0 as i64 * AREA.1 as i64, "{count} blocks");
    }
}

/// The owner's table, seen through the tab: three blocks are two on top and
/// one stretched across the bottom.
#[test]
fn three_blocks_follow_the_owners_drawing() {
    let tab = grid_tab(3);
    let layout = tab.cells(AREA);
    let rect = |id: &str| layout.cells.iter().find(|c| c.block == id).unwrap().rect;
    assert_eq!(rect("b0").y, 0);
    assert_eq!(rect("b1").y, 0);
    assert_eq!(rect("b2").y, rect("b0").height);
    assert_eq!(rect("b2").width, AREA.0);
}

/// Insertion must refuse by value, and give the block back: an AI connection
/// whose block vanished would be cut.
#[test]
fn a_grid_with_no_room_gives_the_block_back() {
    let small = (300, 200);
    let mut tab = Tab::new("t".into(), true);
    assert!(tab.add(block("a"), small).is_ok());
    let refused = tab
        .add(block("b"), small)
        .expect_err("no room for a second");
    assert_eq!(refused.id, "b");
    assert_eq!(
        tab.blocks.len(),
        1,
        "the refused block is not half-inserted"
    );
    assert_eq!(tab.cells(small).cells.len(), 1);
}

#[test]
fn removing_a_block_gives_its_cell_to_the_others() {
    let mut tab = grid_tab(2);
    assert!(tab.remove("b1").is_some());
    let layout = tab.cells(AREA);
    assert_eq!(layout.cells.len(), 1);
    assert_eq!(layout.cells[0].rect, Rect::new(AREA.0, AREA.1));
}

#[test]
fn removing_by_session_leaves_no_dangling_leaf() {
    let mut tab = grid_tab(3);
    tab.remove_sessions(&["s-b0".to_string(), "s-b2".to_string()]);
    assert_eq!(tab.blocks.len(), 1);
    assert_eq!(tab.cells(AREA).cells.len(), 1);
}

#[test]
fn swapping_exchanges_the_two_cells_and_nothing_else() {
    let mut tab = grid_tab(4);
    let before = tab.cells(AREA);
    let rect = |l: &Layout, id: &str| l.cells.iter().find(|c| c.block == id).unwrap().rect;

    assert!(tab.swap("b0", "b3"));
    let after = tab.cells(AREA);
    assert_eq!(rect(&after, "b0"), rect(&before, "b3"));
    assert_eq!(rect(&after, "b3"), rect(&before, "b0"));
    assert_eq!(rect(&after, "b1"), rect(&before, "b1"));
    assert!(!tab.swap("b0", "b0"));
    assert!(!tab.swap("b0", "nope"));
}

#[test]
fn leaving_the_grid_keeps_the_rectangles_and_entering_it_loses_no_block() {
    let mut tab = grid_tab(4);
    let cells = tab.cells(AREA);
    assert!(tab.set_format(false, AREA).is_empty());
    assert!(!tab.is_grid());
    for block in &tab.blocks {
        let free = block.free.expect("a free block has geometry");
        let cell = cells.cells.iter().find(|c| c.block == block.id).unwrap();
        assert_eq!((free.x, free.y), (cell.rect.x as f32, cell.rect.y as f32));
    }

    assert!(tab.set_format(true, AREA).is_empty());
    assert!(tab.is_grid());
    assert_eq!(tab.blocks.len(), 4);
    assert!(tab.blocks.iter().all(|b| b.free.is_none()));
    assert_eq!(tab.cells(AREA).cells.len(), 4);
}

/// Entering a grid on a screen that cannot hold everyone returns the surplus.
#[test]
fn entering_a_grid_that_is_too_small_returns_the_surplus() {
    let mut tab = Tab::new("t".into(), false);
    for index in 0..3 {
        assert!(tab.add(block(&format!("b{index}")), AREA).is_ok());
    }
    let overflow = tab.set_format(true, (300, 200));
    assert_eq!(tab.blocks.len() + overflow.len(), 3, "nothing is lost");
    assert!(!overflow.is_empty());
}

#[test]
fn a_cramped_cell_is_flagged_in_its_row() {
    let tab = grid_tab(2);
    let mut state = state_with(tab);
    // The window shrinks after the blocks opened: the model never refuses.
    state.canvas = (300.0, 200.0);
    let shown = rows(&state);
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|row| row.grid && row.cramped));

    state.canvas = (AREA.0 as f32, AREA.1 as f32);
    assert!(rows(&state).iter().all(|row| !row.cramped));
}

#[test]
fn drag_marks_the_source_and_the_target_only() {
    let mut state = state_with(grid_tab(3));
    state.drag = Some(Drag {
        block: "b0".into(),
        target: Some("b2".into()),
        edge: None,
        refused: false,
    });
    let shown = rows(&state);
    let by = |id: &str| shown.iter().find(|r| r.id == id).unwrap().clone();
    assert!(by("b0").dragging && !by("b0").dropping);
    assert!(by("b2").dropping && !by("b2").dragging);
    assert!(!by("b1").dragging && !by("b1").dropping);
}

#[test]
fn an_unmeasured_canvas_uses_the_fallback_area() {
    let state = Workspaces::default();
    assert_eq!(state.area(), FALLBACK_AREA);
}

/// The second block opened before the page reported its size must still land
/// in the grid, beside the first, and not be refused for a zero-sized area.
#[test]
fn two_blocks_before_the_first_size_share_the_grid() {
    let mut state = Workspaces::default();
    let mut tab = Tab::new("t".into(), true);
    let area = state.area();
    assert!(tab.add(block("a"), area).is_ok());
    assert!(tab.add(block("b"), area).is_ok());
    state.tabs.push(tab);
    assert_eq!(state.tabs[0].cells(area).cells.len(), 2);
}

#[test]
fn an_edge_drop_marks_only_the_target_with_its_side() {
    let mut state = state_with(grid_tab(3));
    state.drag = Some(Drag {
        block: "b0".into(),
        target: Some("b2".into()),
        edge: Some(Edge::Top),
        refused: true,
    });
    let shown = rows(&state);
    let by = |id: &str| shown.iter().find(|r| r.id == id).unwrap().clone();
    assert!(by("b2").dropping && by("b2").drop_edge == 3 && by("b2").drop_refused);
    assert!(!by("b1").dropping && by("b1").drop_edge == 0 && !by("b1").drop_refused);
}

#[test]
fn zone_at_tells_the_middle_from_an_edge() {
    let tab = grid_tab(2);
    let cell = tab.cells(AREA).cells[0].rect;
    let (mx, my) = (
        (cell.x + cell.width / 2) as f32,
        (cell.y + cell.height / 2) as f32,
    );
    let (block, edge) = tab.zone_at(AREA, mx, my).unwrap();
    assert_eq!((block.as_str(), edge), ("b0", None));
    let (_, edge) = tab.zone_at(AREA, cell.x as f32 + 5.0, my).unwrap();
    assert_eq!(edge, Some(Edge::Left));
}
