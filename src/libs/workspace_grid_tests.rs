use super::*;
use std::collections::HashSet;

const BIG: (i32, i32) = (1601, 901);

fn ids(grid: &Grid) -> HashSet<String> {
    grid.blocks().into_iter().collect()
}
/// Inserts and insists the slot was placed: a refusal here is a test failure.
fn place(grid: &mut Grid, slot: &str, near: Option<&str>, area: (i32, i32)) {
    assert_eq!(
        grid.insert(slot, near, area),
        Ok(Placement::Placed),
        "{slot}"
    );
}

fn build(count: usize, area: (i32, i32)) -> Grid {
    let mut grid = Grid::new();
    for n in 0..count {
        place(&mut grid, &format!("b{n}"), None, area);
    }
    grid
}

fn check_tree(node: &Node, depth: usize) {
    assert!(depth <= MAX_DEPTH);
    if let Node::Split {
        direction,
        ratios,
        children,
        ..
    } = node
    {
        assert!(
            (2..=MAX_CHILDREN).contains(&children.len()),
            "empty or lone split"
        );
        assert_eq!(ratios.len(), children.len());
        assert!(ratios.iter().all(|r| *r > 0.0 && r.is_finite()));
        assert!((ratios.iter().sum::<f32>() - 1.0).abs() < 1e-3);
        for child in children {
            if let Node::Split {
                direction: inner,
                children: grand,
                area: inner_area,
                ..
            } = child
            {
                assert!(
                    *inner_area
                        || inner != direction
                        || children.len() - 1 + grand.len() > MAX_CHILDREN,
                    "mergeable nesting left behind"
                );
            }
            check_tree(child, depth + 1);
        }
    }
}

/// Cells must cover the area exactly once: area sum matches, none overlap, all
/// inside.
fn assert_tiles(grid: &Grid, w: i32, h: i32) {
    let layout = grid.layout(w, h);
    if grid.is_empty() {
        assert!(layout.cells.is_empty());
        return;
    }
    let total: i64 = layout.cells.iter().map(|c| c.rect.area()).sum();
    assert_eq!(total, i64::from(w) * i64::from(h), "gap or overlap in area");
    for (i, a) in layout.cells.iter().enumerate() {
        let r = a.rect;
        assert!(r.x >= 0 && r.y >= 0 && r.x + r.width <= w && r.y + r.height <= h);
        assert!(r.width >= 0 && r.height >= 0);
        for b in &layout.cells[i + 1..] {
            let s = b.rect;
            let apart = r.x + r.width <= s.x
                || s.x + s.width <= r.x
                || r.y + r.height <= s.y
                || s.y + s.height <= r.y
                || r.area() == 0
                || s.area() == 0;
            assert!(apart, "cells overlap: {r:?} {s:?}");
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }
}

#[test]
fn first_block_fills_everything() {
    let grid = build(1, BIG);
    let layout = grid.layout(BIG.0, BIG.1);
    assert_eq!(layout.cells[0].rect, Rect::new(BIG.0, BIG.1));
    assert!(layout.dividers.is_empty());
}

#[test]
fn insert_without_a_target_grows_evenly() {
    // 2 side by side, 3 splits one half, 4 is a 2x2 (Column of two Rows).
    let two = build(2, BIG);
    assert_eq!(two.layout(BIG.0, BIG.1).cells.len(), 2);
    let four = build(4, BIG);
    let cells = four.layout(BIG.0, BIG.1).cells;
    let widths: HashSet<i32> = cells.iter().map(|c| c.rect.width / 10).collect();
    assert!(widths.len() <= 2, "four cells should be near-equal columns");
    assert!(cells.iter().all(|c| !c.cramped));
    check_tree(four.tree().unwrap(), 0);
}

#[test]
fn fourth_block_can_hold_three() {
    let mut grid = build(4, (3200, 1800));
    grid.split("b3", Direction::Column, "x1", (3200, 1800))
        .unwrap();
    grid.split("x1", Direction::Row, "x2", (3200, 1800))
        .unwrap();
    assert_eq!(grid.blocks().len(), 6);
    assert_tiles(&grid, 3200, 1800);
}

#[test]
fn duplicate_never_replaces() {
    let mut grid = build(2, BIG);
    assert_eq!(grid.insert("b0", None, BIG), Err(GridError::Duplicate));
    assert_eq!(
        grid.split("b0", Direction::Row, "b1", BIG),
        Err(GridError::Duplicate)
    );
    assert_eq!(grid.blocks().len(), 2);
}

#[test]
fn remove_collapses_into_sibling() {
    let mut grid = build(2, BIG);
    assert!(grid.remove("b1"));
    assert_eq!(grid.tree(), Some(&leaf("b0")));
    assert!(grid.remove("b0"));
    assert!(grid.is_empty());
    assert!(!grid.remove("b0"));
}

#[test]
fn removing_from_a_nested_split_merges_up() {
    let mut grid = Grid::new();
    place(&mut grid, "a", None, BIG);
    grid.split("a", Direction::Row, "b", BIG).unwrap();
    grid.split("b", Direction::Column, "c", BIG).unwrap();
    grid.remove("c");
    // Back to a single flat Row of two, no leftover one-child split.
    check_tree(grid.tree().unwrap(), 0);
    assert_eq!(grid.layout(BIG.0, BIG.1).cells.len(), 2);
}

#[test]
fn swap_exchanges_cells_and_keeps_shape() {
    let mut grid = build(4, BIG);
    let before = grid.layout(BIG.0, BIG.1);
    grid.swap("b0", "b3").unwrap();
    let after = grid.layout(BIG.0, BIG.1);
    let rect = |l: &Layout, id: &str| l.cells.iter().find(|c| c.block == id).unwrap().rect;
    assert_eq!(rect(&before, "b0"), rect(&after, "b3"));
    assert_eq!(rect(&before, "b3"), rect(&after, "b0"));
    assert_eq!(grid.swap("b0", "nope"), Err(GridError::Unknown));
}

#[test]
fn relocate_is_atomic() {
    let mut grid = build(3, (400, 240));
    let before = grid.clone();
    // No room anywhere at this size: refused and untouched.
    assert!(grid
        .relocate("b0", "b1", Direction::Column, (400, 240))
        .is_err());
    assert_eq!(grid, before);
    let mut roomy = build(3, BIG);
    roomy.relocate("b0", "b2", Direction::Column, BIG).unwrap();
    assert_eq!(roomy.blocks().len(), 3);
    assert_tiles(&roomy, BIG.0, BIG.1);
}

#[test]
fn minimum_cell_refuses_instead_of_producing_a_sliver() {
    let tight = (MIN_CELL_WIDTH * 2 - 1, MIN_CELL_HEIGHT);
    let mut grid = Grid::new();
    place(&mut grid, "a", None, tight);
    assert_eq!(grid.insert("b", None, tight), Ok(Placement::Overflow));
    assert_eq!(grid.blocks(), vec!["a".to_string()]);
}

#[test]
fn shrinking_the_area_flags_cells_but_still_tiles() {
    let grid = build(6, (3200, 1800));
    for (w, h) in [(300, 200), (50, 50), (1, 1), (1001, 737)] {
        assert_tiles(&grid, w, h);
    }
    assert!(grid.layout(300, 200).cells.iter().all(|c| c.cramped));
}

#[test]
fn odd_sizes_tile_with_no_seam() {
    for w in [1001, 1003, 1599, 1921] {
        for h in [701, 733, 1079] {
            assert_tiles(&build(7, (w.max(3200), h.max(1800))), w, h);
        }
    }
}

#[test]
fn divider_moves_and_clamps() {
    let mut grid = build(2, BIG);
    let divider = grid.layout(BIG.0, BIG.1).dividers[0].clone();
    let applied = grid.set_divider(&divider.path, 0, 0, BIG).unwrap();
    assert_eq!(applied, MIN_CELL_WIDTH);
    let moved = grid.layout(BIG.0, BIG.1);
    assert_eq!(moved.dividers[0].position, MIN_CELL_WIDTH);
    assert!(moved.cells.iter().all(|c| !c.cramped));
    let applied = grid.set_divider(&divider.path, 0, 99999, BIG).unwrap();
    assert_eq!(applied, BIG.0 - MIN_CELL_WIDTH);
    assert_tiles(&grid, BIG.0, BIG.1);
    // Too small to honour the minimum: refused, unchanged.
    let before = grid.clone();
    assert_eq!(
        grid.set_divider(&divider.path, 0, 10, (100, 100)),
        Err(GridError::NoRoom)
    );
    assert_eq!(grid, before);
}

#[test]
fn divider_inside_a_nested_split() {
    let mut grid = build(4, BIG);
    let layout = grid.layout(BIG.0, BIG.1);
    let nested = layout.dividers.iter().find(|d| !d.path.is_empty()).unwrap();
    let want = nested.position + 40;
    let applied = grid
        .set_divider(&nested.path, nested.index, want, BIG)
        .unwrap();
    assert_eq!(applied, want);
    check_tree(grid.tree().unwrap(), 0);
    assert_tiles(&grid, BIG.0, BIG.1);
}

#[test]
fn json_round_trip_and_validation() {
    let grid = build(5, (3200, 1800));
    let text = serde_json::to_string(&grid).unwrap();
    let back: Grid = serde_json::from_str(&text).unwrap();
    assert_eq!(Grid::from_tree(back.tree().cloned()).unwrap(), grid);

    let lone = Node::Split {
        direction: Direction::Row,
        ratios: vec![1.0],
        children: vec![leaf("a")],
        area: false,
    };
    assert!(Grid::from_tree(Some(lone)).is_err());
    let dup = Node::Split {
        direction: Direction::Row,
        ratios: vec![1.0, 1.0],
        children: vec![leaf("a"), leaf("a")],
        area: false,
    };
    assert!(Grid::from_tree(Some(dup)).is_err());
    let zero = Node::Split {
        direction: Direction::Row,
        ratios: vec![0.0, 1.0],
        children: vec![leaf("a"), leaf("b")],
        area: false,
    };
    assert!(Grid::from_tree(Some(zero)).is_err());
    let mut deep = leaf("z");
    for n in 0..40 {
        deep = Node::Split {
            direction: Direction::Row,
            ratios: vec![1.0, 1.0],
            children: vec![deep, leaf(&format!("d{n}"))],
            area: false,
        };
    }
    assert!(Grid::from_tree(Some(deep)).is_err());
}

#[test]
fn random_operations_never_lose_or_duplicate_a_block() {
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut grid = Grid::new();
        let mut reference: HashSet<String> = HashSet::new();
        let mut counter = 0;
        let areas = [(3200, 1800), (1601, 901), (700, 400), (1001, 737)];
        for _ in 0..300 {
            let area = areas[rng.next(areas.len())];
            let pick = |rng: &mut Rng, set: &HashSet<String>| {
                let mut v: Vec<_> = set.iter().cloned().collect();
                v.sort();
                (!v.is_empty()).then(|| v[rng.next(v.len())].clone())
            };
            match rng.next(6) {
                0 | 1 => {
                    counter += 1;
                    let id = format!("n{counter}");
                    let near = pick(&mut rng, &reference).filter(|_| rng.next(2) == 0);
                    let before = grid.clone();
                    let expected = before.arranged(&id, near.as_deref());
                    let before_items = {
                        let mut items = Vec::new();
                        if let Some(root) = before.tree() {
                            root.items(true, &mut items);
                        }
                        items.len()
                    };
                    let placed = grid.insert(&id, near.as_deref(), area).unwrap();
                    if placed == Placement::Placed {
                        reference.insert(id);
                    } else {
                        assert_eq!(
                            grid, before,
                            "seed {seed}: overflow must not touch the grid"
                        );
                    }
                    // Automatic insertion uses the table whenever it fits.
                    if let (None, Some(table)) = (near.as_deref(), expected) {
                        if table.cramped_cells(area) <= before.cramped_cells(area) {
                            assert_eq!(grid, table, "seed {seed}: not the table");
                            table::assert_table_shape(grid.tree().unwrap(), before_items + 1);
                        }
                    }
                }
                2 => {
                    if let Some(id) = pick(&mut rng, &reference) {
                        assert!(grid.remove(&id));
                        reference.remove(&id);
                    }
                }
                3 => {
                    if let (Some(a), Some(b)) =
                        (pick(&mut rng, &reference), pick(&mut rng, &reference))
                    {
                        grid.swap(&a, &b).unwrap();
                    }
                }
                4 => {
                    if let (Some(a), Some(b)) =
                        (pick(&mut rng, &reference), pick(&mut rng, &reference))
                    {
                        let dir = [Direction::Row, Direction::Column][rng.next(2)];
                        let _ = grid.relocate(&a, &b, dir, area);
                    }
                }
                _ => {
                    let dividers = grid.layout(area.0, area.1).dividers;
                    if !dividers.is_empty() {
                        let d = &dividers[rng.next(dividers.len())];
                        let to = rng.next(area.0.max(area.1) as usize) as i32;
                        let _ = grid.set_divider(&d.path, d.index, to, area);
                    }
                }
            }
            assert_eq!(ids(&grid), reference, "seed {seed}");
            assert_eq!(grid.blocks().len(), reference.len(), "duplicate id");
            if let Some(root) = grid.tree() {
                check_tree(root, 0);
            }
            assert_tiles(&grid, area.0, area.1);
        }
    }
}

// The table shapes the owner drew, with their own helpers. A file of its own
// only because the two together pass the 500-line limit.
#[path = "workspace_grid_table_tests.rs"]
mod table;

fn rect_of(grid: &Grid, block: &str, area: (i32, i32)) -> Rect {
    let layout = grid.layout(area.0, area.1);
    layout.cells.iter().find(|c| c.block == block).unwrap().rect
}

/// Dropping on the left or top edge puts the block in the first half; on the
/// right or bottom, in the second.
#[test]
fn an_edge_drop_puts_the_block_on_that_side() {
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        let mut grid = build(2, BIG);
        grid.relocate_edge("b0", "b1", edge, BIG).unwrap();
        let (moved, target) = (rect_of(&grid, "b0", BIG), rect_of(&grid, "b1", BIG));
        match edge {
            Edge::Left => assert!(moved.x < target.x && moved.y == target.y),
            Edge::Right => assert!(moved.x > target.x && moved.y == target.y),
            Edge::Top => assert!(moved.y < target.y && moved.x == target.x),
            Edge::Bottom => assert!(moved.y > target.y && moved.x == target.x),
        }
        assert_eq!(ids(&grid).len(), 2, "nothing lost or duplicated");
    }
}

/// Dropping one block on the bottom edge of the other stacks them, full width.
#[test]
fn an_edge_drop_can_build_a_nested_shape() {
    let mut grid = Grid::new();
    place(&mut grid, "a", None, BIG);
    place(&mut grid, "b", None, BIG);
    grid.relocate_edge("a", "b", Edge::Bottom, BIG).unwrap();
    let (a, b) = (rect_of(&grid, "a", BIG), rect_of(&grid, "b", BIG));
    assert_eq!((a.x, a.width), (b.x, b.width), "stacked, full width");
    assert!(a.y > b.y);
}

#[test]
fn an_edge_drop_that_leaves_no_room_changes_nothing() {
    let mut grid = build(3, (400, 240));
    let before = grid.clone();
    let result = grid.relocate_edge("b0", "b1", Edge::Top, (400, 240));
    assert_eq!(result, Err(GridError::NoRoom));
    assert_eq!(grid, before);
}
