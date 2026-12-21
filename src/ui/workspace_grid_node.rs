//! Types, geometry and tree surgery of the grid; the operations live in
//! `workspace_grid`.

// Step 1 of docs/plans/2026-12-21-workspace-em-grid.md: the model lands
// before the interface that draws it, so nothing calls it yet. Step 2
// wires it in and takes this line out.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

pub(crate) type BlockId = String;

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
    },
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
            let only = children.remove(0);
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
