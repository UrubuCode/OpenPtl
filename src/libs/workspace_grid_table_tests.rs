//! The shapes from the owner's own diagram, asserted as real rectangles.
//!
//! Counting cells and checking they tile is what let step 1 ship a grid that
//! did not match his drawing: every invariant held and every position was
//! wrong. These assert the positions.

use super::*;

/// The owner's table, count by count: cells per row, top row first.
const TABLE: [&[usize]; 8] = [
    &[1],
    &[2],
    &[2, 1],
    &[2, 2],
    &[3, 2],
    &[3, 3],
    &[4, 3],
    &[4, 4],
];

const REAL: (i32, i32) = (1600, 900);

/// Groups cells (already in reading order) by row and asserts the real
/// rectangles: every row spans the full width with equal cells, the rows share
/// the height, and nothing is out of reading order.
fn assert_table_rects(grid: &Grid, count: usize, (w, h): (i32, i32)) {
    let cells = grid.layout(w, h).cells;
    let want = TABLE[count - 1];
    assert_eq!(cells.len(), count);
    let names: Vec<_> = cells.iter().map(|c| c.block.clone()).collect();
    let expected: Vec<_> = (0..count).map(|n| format!("b{n}")).collect();
    assert_eq!(names, expected, "reading order, count {count}");

    let mut next = 0;
    for (row, len) in want.iter().enumerate() {
        let cells = &cells[next..next + len];
        next += len;
        let rows = want.len() as i32;
        let top = h * row as i32 / rows;
        let bottom = h * (row as i32 + 1) / rows;
        let mut x = 0;
        for cell in cells {
            let r = cell.rect;
            assert!((r.y - top).abs() <= 1, "count {count} row {row} y {r:?}");
            assert!(
                (r.y + r.height - bottom).abs() <= 1,
                "count {count} row {row} height {r:?}"
            );
            assert_eq!(r.x, x, "count {count} row {row} gap {r:?}");
            let share = w / *len as i32;
            assert!(
                (r.width - share).abs() <= 1,
                "count {count} row {row} width {r:?} want {share}"
            );
            x += r.width;
        }
        assert_eq!(x, w, "count {count} row {row} does not span the area");
    }
    assert_eq!(next, count);
}

#[test]
fn automatic_insertion_follows_the_owners_table() {
    for count in 1..=8 {
        let grid = build(count, REAL);
        assert_table_rects(&grid, count, REAL);
        assert_tiles(&grid, REAL.0, REAL.1);
        check_tree(grid.tree().unwrap(), 0);
    }
}

#[test]
fn exact_rectangles_for_three_and_five() {
    let rect = |g: &Grid, id: &str| {
        g.layout(REAL.0, REAL.1)
            .cells
            .iter()
            .find(|c| c.block == id)
            .unwrap()
            .rect
    };
    let r = |x, y, width, height| Rect {
        x,
        y,
        width,
        height,
    };
    let three = build(3, REAL);
    assert_eq!(rect(&three, "b0"), r(0, 0, 800, 450));
    assert_eq!(rect(&three, "b1"), r(800, 0, 800, 450));
    assert_eq!(rect(&three, "b2"), r(0, 450, 1600, 450));
    // At five the table moves the 3rd block: it goes up, and the bottom row of
    // two stretches (P1: no blank cell).
    let five = build(5, REAL);
    assert_eq!(rect(&five, "b2").y, 0);
    assert_eq!(rect(&five, "b3"), r(0, 450, 800, 450));
    assert_eq!(rect(&five, "b4"), r(800, 450, 800, 450));
}

#[test]
fn a_ninth_block_subdivides_a_cell_and_the_area_stays_full() {
    let mut grid = build(8, (3200, 1800));
    place(&mut grid, "b8", None, (3200, 1800));
    assert_eq!(grid.blocks().len(), 9);
    // The root area still has eight items; one of them is now an area.
    let mut items = Vec::new();
    grid.tree().unwrap().items(true, &mut items);
    assert_eq!(items.len(), MAX_AREA_ITEMS);
    assert_tiles(&grid, 3200, 1800);
    check_tree(grid.tree().unwrap(), 0);
}

#[test]
fn a_cell_splits_into_equal_parts() {
    let mut grid = build(4, REAL);
    // Block 4 becomes |a|b| over |c|, the owner's "4 with 3 inside".
    place(&mut grid, "x1", Some("b3"), REAL);
    place(&mut grid, "x2", Some("x1"), REAL);
    assert_eq!(grid.blocks().len(), 6);
    let cells = grid.layout(REAL.0, REAL.1).cells;
    let rect = |id: &str| cells.iter().find(|c| c.block == id).unwrap().rect;
    // b3 held 800x450 at the bottom right.
    assert_eq!((rect("b3").width, rect("b3").height), (400, 225));
    assert_eq!((rect("x1").width, rect("x1").height), (400, 225));
    assert_eq!((rect("x2").width, rect("x2").height), (800, 225));
    assert_eq!(rect("x2").x, 800);
    assert_tiles(&grid, REAL.0, REAL.1);
}

#[test]
fn three_way_explicit_split_is_equal() {
    let mut grid = build(2, REAL);
    grid.split("b1", Direction::Column, "c1", REAL).unwrap();
    grid.split("c1", Direction::Column, "c2", REAL).unwrap();
    // Each Column split nests an area of equal halves; the second halves the
    // lower half, which is an equal split of that cell.
    let cells = grid.layout(REAL.0, REAL.1).cells;
    let heights: Vec<_> = cells.iter().map(|c| c.rect.height).collect();
    assert_eq!(heights, vec![900, 450, 225, 225]);
}

#[test]
fn a_subdivided_cell_survives_a_sibling_closing() {
    // Same direction as its parent: without the area mark, flattening would
    // merge b1's pair into the root row and the unit would be gone.
    let mut grid = build(2, REAL);
    grid.split("b1", Direction::Row, "x", REAL).unwrap();
    check_tree(grid.tree().unwrap(), 0);
    let Some(Node::Split { children, .. }) = grid.tree() else {
        panic!("expected a split");
    };
    assert!(matches!(children[1], Node::Split { area: true, .. }));
    // The table counts it as one item: adding a block makes 3 items, not 4.
    place(&mut grid, "n", None, REAL);
    let mut items = Vec::new();
    grid.tree().unwrap().items(true, &mut items);
    assert_eq!(items.len(), 3);
    assert_eq!(grid.blocks(), vec!["b0", "b1", "x", "n"]);
    // Closing a sibling keeps the pair together, and a pair reduced to one
    // block dissolves into it.
    assert!(grid.remove("b0"));
    assert!(grid.remove("n"));
    let Some(Node::Split { area: true, .. }) = grid.tree() else {
        panic!("the survivor of a collapsed area is the area");
    };
    assert!(grid.remove("x"));
    assert_eq!(grid.tree(), Some(&leaf("b1")));
}

#[test]
fn a_refused_block_is_reported_never_dropped() {
    let tight = (MIN_CELL_WIDTH * 2 - 1, MIN_CELL_HEIGHT);
    let mut grid = Grid::new();
    place(&mut grid, "a", None, tight);
    let before = grid.clone();
    assert_eq!(grid.insert("b", None, tight), Ok(Placement::Overflow));
    assert_eq!(grid, before, "an overflow leaves the grid untouched");
    // The caller's answer: a grid of its own for the slot.
    let own = Grid::single("b");
    assert_eq!(own.blocks(), vec!["b".to_string()]);
}

#[test]
fn leaves_are_opaque_slots_not_connections() {
    // The same connection twice is two slots; the tree never sees a connection.
    let mut grid = Grid::new();
    place(&mut grid, "slot-1", None, REAL);
    place(&mut grid, "slot-2", None, REAL);
    assert_eq!(grid.blocks(), vec!["slot-1", "slot-2"]);
}

#[test]
fn area_mark_round_trips_and_old_trees_still_load() {
    let mut grid = build(2, REAL);
    grid.split("b1", Direction::Row, "x", REAL).unwrap();
    let text = serde_json::to_string(&grid).unwrap();
    let back: Grid = serde_json::from_str(&text).unwrap();
    assert_eq!(back, grid);
    // A tree stored before the mark existed has none: it loads as no area.
    let old = r#"{"kind":"split","direction":"row","ratios":[0.5,0.5],"children":[{"kind":"leaf","block":"a"},{"kind":"leaf","block":"b"}]}"#;
    let node: Node = serde_json::from_str(old).unwrap();
    assert!(Grid::from_tree(Some(node)).is_ok());
}

/// Structure of the table for `count` items, read from the tree.
pub(super) fn assert_table_shape(node: &Node, count: usize) {
    match (count, node) {
        (1, Node::Leaf { .. }) => {}
        (
            2,
            Node::Split {
                direction,
                children,
                ..
            },
        ) => {
            assert_eq!(*direction, Direction::Row);
            assert_eq!(children.len(), 2);
        }
        (
            n,
            Node::Split {
                direction,
                children,
                ..
            },
        ) => {
            assert_eq!(*direction, Direction::Column, "{n} items");
            assert_eq!(children.len(), 2);
            let row = |c: &Node| match c {
                Node::Split {
                    area: false,
                    children,
                    ..
                } => children.len(),
                _ => 1,
            };
            assert_eq!(
                [row(&children[0]), row(&children[1])],
                [n.div_ceil(2), n / 2],
                "{n} items"
            );
        }
        _ => panic!("not a table: {node:?}"),
    }
}
