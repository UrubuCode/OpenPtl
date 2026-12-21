//! Types, geometry and tree surgery of the grid; the operations live in
//! `workspace_grid`.

// Unused for now, each waiting on a step the plan already names, not on a
// decision: `set_divider` and `axis_min` are the draggable dividers (P5 of
// docs/plans/2026-12-21-workspace-em-grid.md, deliberately not drawn yet),
// and `single`, `tree` and `is_empty` are the one-slot grid a refused block
// gets and the accessors a saved workspace reads.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

/// The id of a leaf. It is an **opaque slot**, never a connection id: the same
/// connection may be open twice in one workspace, and a tree refuses duplicate
/// leaves. What a slot opens lives in a table outside the tree.
pub(crate) type BlockId = String;
/// Most items one area holds before it is "full": two rows of four, the last
/// line of the owner's table. Past it a cell is subdivided instead.
pub(crate) const MAX_AREA_ITEMS: usize = MAX_CHILDREN * 2;

/// Most children one split may have: "any cell can divide into four".
pub(crate) const MAX_CHILDREN: usize = 4;
/// Smallest usable cell. Below this a terminal is not a terminal.
pub(crate) const MIN_CELL_WIDTH: i32 = 200;
pub(crate) const MIN_CELL_HEIGHT: i32 = 120;
/// A saved tree deeper than this is refused; guards recursion against bad data.
pub(super) const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    /// Children side by side, dividers vertical.
    Row,
    /// Children stacked, dividers horizontal.
    Column,
}

/// A side of a cell: where a dropped block lands when it splits the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    /// The split this edge makes: left and right put cells side by side.
    pub(crate) fn direction(self) -> Direction {
        match self {
            Edge::Left | Edge::Right => Direction::Row,
            Edge::Top | Edge::Bottom => Direction::Column,
        }
    }

    /// Whether the dropped block takes the first half (left or top).
    pub(crate) fn before(self) -> bool {
        matches!(self, Edge::Left | Edge::Top)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Rect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Rect {
    pub(crate) fn new(width: i32, height: i32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub(super) fn area(&self) -> i64 {
        i64::from(self.width) * i64::from(self.height)
    }

    pub(super) fn is_cramped(&self) -> bool {
        self.width < MIN_CELL_WIDTH || self.height < MIN_CELL_HEIGHT
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Node {
    Leaf {
        block: BlockId,
    },
    Split {
        direction: Direction,
        ratios: Vec<f32>,
        children: Vec<Node>,
        /// Marks the root of an *area*: a cell that was subdivided and is
        /// still one unit. Flattening never merges an area into its parent,
        /// so "a block divided into 3" survives when a sibling closes, and
        /// table reflow can count the items of one level. The grid's own root
        /// is an area whatever its mark says.
        #[serde(default, skip_serializing_if = "is_false")]
        area: bool,
    },
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// What `Grid::insert` did. A refusal is a value, not a dropped block: the
/// caller owns the slot and must open it somewhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "Overflow means the slot is NOT in this grid; open it in a new workspace"]
pub(crate) enum Placement {
    Placed,
    /// No cell could take the slot without going under the minimum size. The
    /// grid is untouched. The caller must give the slot its own workspace tab
    /// (`Grid::single`); it must never be discarded.
    Overflow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GridError {
    /// The id is already in the grid; nothing is replaced.
    Duplicate,
    /// The named block is not in the grid.
    Unknown,
    /// The operation would leave a cell under the minimum; nothing changed.
    NoRoom,
    /// The tree read from storage breaks an invariant.
    Invalid(&'static str),
}

/// One block's cell. `cramped` means the interface must show the problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) block: BlockId,
    pub(crate) rect: Rect,
    pub(crate) cramped: bool,
}

/// A draggable boundary between two siblings of one split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Divider {
    /// Child indices from the root to the split that owns this divider.
    pub(crate) path: Vec<usize>,
    /// Sits between child `index` and `index + 1`.
    pub(crate) index: usize,
    pub(crate) direction: Direction,
    /// Rectangle of the owning split: the handle spans it across the axis.
    pub(crate) span: Rect,
    /// Absolute coordinate along the axis (x for Row, y for Column).
    pub(crate) position: i32,
}

/// What the interface renders and hit-tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) cells: Vec<Cell>,
    pub(crate) dividers: Vec<Divider>,
}

pub(super) fn leaf(block: &str) -> Node {
    Node::Leaf {
        block: block.to_string(),
    }
}

/// A split of equal parts: the owner's cells are always equal.
pub(super) fn split_of(direction: Direction, children: Vec<Node>, area: bool) -> Node {
    let share = 1.0 / children.len() as f32;
    Node::Split {
        direction,
        ratios: vec![share; children.len()],
        children,
        area,
    }
}

/// The table: up to two items one row; from three, two rows with the top one
/// holding the rounded-up half. A row of one item is the item itself, so a lone
/// bottom cell stretches across. `None` for no items or more than
/// [`MAX_AREA_ITEMS`].
pub(super) fn arrange(mut items: Vec<Node>) -> Option<Node> {
    let row = |mut cells: Vec<Node>| match cells.len() {
        1 => cells.remove(0),
        _ => split_of(Direction::Row, cells, false),
    };
    match items.len() {
        0 => None,
        1 => items.pop(),
        2 => Some(split_of(Direction::Row, items, true)),
        n if n <= MAX_AREA_ITEMS => {
            let bottom = items.split_off(n.div_ceil(2));
            Some(split_of(
                Direction::Column,
                vec![row(items), row(bottom)],
                true,
            ))
        }
        _ => None,
    }
}

/// Minimum extent along the axis of a split.
pub(super) fn axis_min(direction: Direction) -> i32 {
    match direction {
        Direction::Row => MIN_CELL_WIDTH,
        Direction::Column => MIN_CELL_HEIGHT,
    }
}

/// Splits `rect` among children. Edges are rounded cumulative positions and the
/// last edge is the exact end, so cells tile with no seam and no overlap.
pub(super) fn child_rects(rect: Rect, direction: Direction, ratios: &[f32]) -> Vec<Rect> {
    let total: f64 = ratios.iter().map(|r| f64::from(*r)).sum();
    let extent = match direction {
        Direction::Row => rect.width,
        Direction::Column => rect.height,
    };
    let mut cumulative = 0.0;
    let mut start = 0;
    let mut out = Vec::with_capacity(ratios.len());
    for (index, ratio) in ratios.iter().enumerate() {
        cumulative += f64::from(*ratio) / total;
        let end = if index + 1 == ratios.len() {
            extent
        } else {
            ((cumulative * f64::from(extent)).round() as i32).clamp(start, extent)
        };
        out.push(match direction {
            Direction::Row => Rect {
                x: rect.x + start,
                width: end - start,
                ..rect
            },
            Direction::Column => Rect {
                y: rect.y + start,
                height: end - start,
                ..rect
            },
        });
        start = end;
    }
    out
}

impl Node {
    pub(super) fn collect(&self, out: &mut Vec<BlockId>) {
        match self {
            Node::Leaf { block } => out.push(block.clone()),
            Node::Split { children, .. } => children.iter().for_each(|c| c.collect(out)),
        }
    }

    /// The items of one area in reading order: leaves and nested areas. It
    /// looks through the unmarked splits that make up the table itself.
    pub(super) fn items(&self, is_root: bool, out: &mut Vec<Node>) {
        match self {
            Node::Split { children, area, .. } if is_root || !*area => {
                children.iter().for_each(|c| c.items(false, out));
            }
            other => out.push(other.clone()),
        }
    }

    pub(super) fn path_to(&self, id: &str, path: &mut Vec<usize>) -> bool {
        match self {
            Node::Leaf { block } => block == id,
            Node::Split { children, .. } => {
                for (index, child) in children.iter().enumerate() {
                    path.push(index);
                    if child.path_to(id, path) {
                        return true;
                    }
                    path.pop();
                }
                false
            }
        }
    }

    pub(super) fn at_mut(&mut self, path: &[usize]) -> Option<&mut Node> {
        match path.split_first() {
            None => Some(self),
            Some((first, rest)) => match self {
                Node::Split { children, .. } => children.get_mut(*first)?.at_mut(rest),
                Node::Leaf { .. } => None,
            },
        }
    }

    /// Collapses lone children and merges same-direction nesting that fits.
    pub(super) fn normalize(&mut self) {
        let Node::Split {
            direction,
            ratios,
            children,
            area,
        } = self
        else {
            return;
        };
        children.iter_mut().for_each(Node::normalize);

        let mut merged_children = Vec::new();
        let mut merged_ratios = Vec::new();
        let count = children.len();
        for (position, (child, ratio)) in std::mem::take(children)
            .into_iter()
            .zip(ratios.iter())
            .enumerate()
        {
            let after = count - position - 1;
            match child {
                Node::Split {
                    direction: inner_direction,
                    ratios: inner_ratios,
                    children: inner,
                    area: false,
                } if inner_direction == *direction
                    && merged_children.len() + after + inner.len() <= MAX_CHILDREN =>
                {
                    let inner_total: f32 = inner_ratios.iter().sum();
                    for (grandchild, inner_ratio) in inner.into_iter().zip(inner_ratios) {
                        merged_ratios.push(ratio * inner_ratio / inner_total);
                        merged_children.push(grandchild);
                    }
                }
                other => {
                    merged_ratios.push(*ratio);
                    merged_children.push(other);
                }
            }
        }
        // Merging can change `count`, but a merge only happens when the result
        // still fits, so the cap holds; one pass is enough because children
        // were normalised first.
        let total: f32 = merged_ratios.iter().sum();
        merged_ratios.iter_mut().for_each(|r| *r /= total);
        *ratios = merged_ratios;
        *children = merged_children;
        if children.len() == 1 {
            let was_area = *area;
            let mut only = children.remove(0);
            // The survivor of a collapsed area is the area now.
            if let (true, Node::Split { area, .. }) = (was_area, &mut only) {
                *area = true;
            }
            *self = only;
        }
    }

    pub(super) fn layout(&self, rect: Rect, path: &mut Vec<usize>, out: &mut Layout) {
        match self {
            Node::Leaf { block } => out.cells.push(Cell {
                block: block.clone(),
                rect,
                cramped: rect.is_cramped(),
            }),
            Node::Split {
                direction,
                ratios,
                children,
                ..
            } => {
                let rects = child_rects(rect, *direction, ratios);
                for (index, (child, child_rect)) in children.iter().zip(&rects).enumerate() {
                    if index + 1 < children.len() {
                        out.dividers.push(Divider {
                            path: path.clone(),
                            index,
                            direction: *direction,
                            span: rect,
                            position: match direction {
                                Direction::Row => child_rect.x + child_rect.width,
                                Direction::Column => child_rect.y + child_rect.height,
                            },
                        });
                    }
                    path.push(index);
                    child.layout(*child_rect, path, out);
                    path.pop();
                }
            }
        }
    }

    pub(super) fn validate(&self, depth: usize, seen: &mut Vec<BlockId>) -> Result<(), GridError> {
        if depth > MAX_DEPTH {
            return Err(GridError::Invalid("tree too deep"));
        }
        match self {
            Node::Leaf { block } => {
                if block.is_empty() || seen.contains(block) {
                    return Err(GridError::Invalid("empty or duplicate block id"));
                }
                seen.push(block.clone());
                Ok(())
            }
            Node::Split {
                ratios, children, ..
            } => {
                if !(2..=MAX_CHILDREN).contains(&children.len()) || ratios.len() != children.len() {
                    return Err(GridError::Invalid("split needs 2 to 4 children and ratios"));
                }
                if ratios.iter().any(|r| !r.is_finite() || *r <= 0.0) {
                    return Err(GridError::Invalid("ratio must be finite and positive"));
                }
                children
                    .iter()
                    .try_for_each(|c| c.validate(depth + 1, seen))
            }
        }
    }
}
