//! The recursive split grid of a workspace: a tree, not a table.
//!
//! A block has no position. It occupies a leaf, and geometry is computed on
//! demand from the area size and each split's ratios. That is what makes a
//! layout portable between screens and therefore saveable. This module is pure:
//! no interface, no Slint, no I/O. Pixels appear only in [`Grid::layout`].
//!
//! Representation: an N-way split (2 to 4 children) with one ratio per child,
//! kept normalised to sum 1. N-way rather than binary because "divide this
//! cell into four" is then one node and a resize drags one divider between two
//! neighbours; the same-direction nesting a binary tree would need is flattened
//! by [`Node::normalize`]. Four equal cells in a 2x2 are a Column of two Rows,
//! so no shape is a special case.
//!
//! Invariants, all re-established after every mutation: block ids are unique;
//! every split has 2..=4 children and one positive ratio per child; a split
//! never has a lone child; a split whose child splits the same way is merged
//! into it whenever the result still fits in four.
//!
//! Stored form: serde JSON, like the mutation log. A positional format would
//! break on the first field added; JSON tolerates one. Deserialised trees must
//! go through [`Grid::from_tree`], because synced data is not trusted.

// Step 1 of docs/plans/2026-12-21-workspace-em-grid.md: the model lands
// before the interface that draws it, so nothing calls it yet. Step 2
// wires it in and takes this line out.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[path = "workspace_grid_node.rs"]
mod node;
pub(crate) use node::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Grid {
    root: Option<Node>,
}

impl Grid {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Accepts a tree from storage only if it satisfies every invariant, then
    /// normalises it (ratios to sum 1, lone splits collapsed).
    pub(crate) fn from_tree(root: Option<Node>) -> Result<Self, GridError> {
        let Some(mut root) = root else {
            return Ok(Self::new());
        };
        root.validate(0, &mut Vec::new())?;
        root.normalize();
        Ok(Self { root: Some(root) })
    }

    pub(crate) fn tree(&self) -> Option<&Node> {
        self.root.as_ref()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// Block ids in reading order.
    pub(crate) fn blocks(&self) -> Vec<BlockId> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            root.collect(&mut out);
        }
        out
    }

    pub(crate) fn contains(&self, block: &str) -> bool {
        self.path_of(block).is_some()
    }

    fn path_of(&self, block: &str) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        self.root
            .as_ref()?
            .path_to(block, &mut path)
            .then_some(path)
    }

    /// Rectangles of every leaf plus the dividers, for an area at the origin.
    pub(crate) fn layout(&self, width: i32, height: i32) -> Layout {
        let mut out = Layout::default();
        if let Some(root) = &self.root {
            root.layout(Rect::new(width, height), &mut Vec::new(), &mut out);
        }
        out
    }

    /// Adds a block. With `near`, that cell is split; without it, the cell with
    /// the largest area is, along its longer side. Largest-area is what keeps a
    /// grid even with no counting: 1, 2 halves, 3 splits one half, 4 is 2x2.
    /// Nothing is ever replaced; with no room anywhere the call fails and the
    /// block is not added.
    pub(crate) fn insert(
        &mut self,
        block: &str,
        near: Option<&str>,
        area: (i32, i32),
    ) -> Result<(), GridError> {
        if self.contains(block) {
            return Err(GridError::Duplicate);
        }
        if self.root.is_none() {
            self.root = Some(leaf(block));
            return Ok(());
        }
        let layout = self.layout(area.0, area.1);
        let mut candidates: Vec<&Cell> = match near {
            Some(id) => {
                let cell = layout.cells.iter().find(|c| c.block == id);
                vec![cell.ok_or(GridError::Unknown)?]
            }
            None => layout.cells.iter().collect(),
        };
        // Stable sort: ties keep reading order.
        candidates.sort_by_key(|c| std::cmp::Reverse(c.rect.area()));
        for cell in candidates {
            let long = if cell.rect.width >= cell.rect.height {
                Direction::Row
            } else {
                Direction::Column
            };
            let short = match long {
                Direction::Row => Direction::Column,
                Direction::Column => Direction::Row,
            };
            for direction in [long, short] {
                if self.split(&cell.block, direction, block, area).is_ok() {
                    return Ok(());
                }
            }
        }
        Err(GridError::NoRoom)
    }

    /// Splits `target` in `direction`; the new block takes the second half.
    /// Refused, with the grid untouched, if either half would be cramped.
    pub(crate) fn split(
        &mut self,
        target: &str,
        direction: Direction,
        block: &str,
        area: (i32, i32),
    ) -> Result<(), GridError> {
        if self.contains(block) {
            return Err(GridError::Duplicate);
        }
        let path = self.path_of(target).ok_or(GridError::Unknown)?;
        let mut next = self.clone();
        next.split_at(&path, direction, block);
        let layout = next.layout(area.0, area.1);
        let touched = |id: &str| layout.cells.iter().any(|c| c.block == id && c.cramped);
        if touched(target) || touched(block) {
            return Err(GridError::NoRoom);
        }
        *self = next;
        Ok(())
    }

    fn split_at(&mut self, path: &[usize], direction: Direction, block: &str) {
        let Some(root) = self.root.as_mut() else {
            return;
        };
        if let Some((index, parent_path)) = path.split_last().map(|(i, p)| (*i, p)) {
            if let Some(Node::Split {
                direction: parent_direction,
                ratios,
                children,
            }) = root.at_mut(parent_path)
            {
                if *parent_direction == direction && children.len() < MAX_CHILDREN {
                    let half = ratios[index] / 2.0;
                    ratios[index] = half;
                    ratios.insert(index + 1, half);
                    children.insert(index + 1, leaf(block));
                    return;
                }
            }
        }
        if let Some(slot) = root.at_mut(path) {
            let old = std::mem::replace(slot, leaf(block));
            *slot = Node::Split {
                direction,
                ratios: vec![0.5, 0.5],
                children: vec![old, leaf(block)],
            };
        }
    }

    /// Removes a block; its sibling(s) take the space, and a split left with
    /// one child collapses into it. Returns whether it was there.
    pub(crate) fn remove(&mut self, block: &str) -> bool {
        let Some(path) = self.path_of(block) else {
            return false;
        };
        let Some((index, parent_path)) = path.split_last().map(|(i, p)| (*i, p)) else {
            self.root = None;
            return true;
        };
        if let Some(root) = self.root.as_mut() {
            if let Some(Node::Split {
                ratios, children, ..
            }) = root.at_mut(parent_path)
            {
                children.remove(index);
                ratios.remove(index);
            }
            root.normalize();
        }
        true
    }

    /// Drops one block onto another: the two exchange cells. Chosen over
    /// re-inserting because it cannot lose or duplicate a block, never changes
    /// the shape (so no room check can fail), and a drag onto a cell is
    /// unambiguous where re-inserting needs a side. See [`Grid::relocate`] for
    /// the edge-drop variant.
    pub(crate) fn swap(&mut self, a: &str, b: &str) -> Result<(), GridError> {
        let (pa, pb) = (
            self.path_of(a).ok_or(GridError::Unknown)?,
            self.path_of(b).ok_or(GridError::Unknown)?,
        );
        let Some(root) = self.root.as_mut() else {
            return Err(GridError::Unknown);
        };
        if let Some(Node::Leaf { block }) = root.at_mut(&pa) {
            *block = b.to_string();
        }
        if let Some(Node::Leaf { block }) = root.at_mut(&pb) {
            *block = a.to_string();
        }
        Ok(())
    }

    /// Takes `block` out and splits `target` with it, atomically: on failure
    /// the grid is exactly as before.
    pub(crate) fn relocate(
        &mut self,
        block: &str,
        target: &str,
        direction: Direction,
        area: (i32, i32),
    ) -> Result<(), GridError> {
        if block == target {
            return Ok(());
        }
        if !self.contains(block) || !self.contains(target) {
            return Err(GridError::Unknown);
        }
        let mut next = self.clone();
        next.remove(block);
        next.split(target, direction, block, area)?;
        *self = next;
        Ok(())
    }

    /// Moves a divider to the absolute coordinate `position`, clamped so both
    /// neighbours keep the minimum extent. If the split is too small for that,
    /// nothing changes. Returns the position actually applied.
    pub(crate) fn set_divider(
        &mut self,
        path: &[usize],
        index: usize,
        position: i32,
        area: (i32, i32),
    ) -> Result<i32, GridError> {
        let mut rect = Rect::new(area.0, area.1);
        let root = self.root.as_mut().ok_or(GridError::Unknown)?;
        // Walk down computing the rectangle of the owning split.
        let mut node = &*root;
        for step in path {
            let Node::Split {
                direction,
                ratios,
                children,
            } = node
            else {
                return Err(GridError::Unknown);
            };
            rect = *child_rects(rect, *direction, ratios)
                .get(*step)
                .ok_or(GridError::Unknown)?;
            node = children.get(*step).ok_or(GridError::Unknown)?;
        }
        let Some(Node::Split {
            direction, ratios, ..
        }) = root.at_mut(path)
        else {
            return Err(GridError::Unknown);
        };
        if index + 1 >= ratios.len() {
            return Err(GridError::Unknown);
        }
        let rects = child_rects(rect, *direction, ratios);
        let (origin, extent, edge) = match direction {
            Direction::Row => (
                rect.x,
                rect.width,
                (|r: &Rect| (r.x, r.x + r.width)) as fn(&Rect) -> (i32, i32),
            ),
            Direction::Column => (
                rect.y,
                rect.height,
                (|r: &Rect| (r.y, r.y + r.height)) as fn(&Rect) -> (i32, i32),
            ),
        };
        let min = axis_min(*direction);
        let low = edge(&rects[index]).0 + min;
        let high = edge(&rects[index + 1]).1 - min;
        if low > high || extent <= 0 {
            return Err(GridError::NoRoom);
        }
        let applied = position.clamp(low, high);
        let fraction = f64::from(applied - origin) / f64::from(extent);
        let before: f64 = ratios[..index].iter().map(|r| f64::from(*r)).sum();
        let pair = f64::from(ratios[index] + ratios[index + 1]);
        ratios[index] = (fraction - before) as f32;
        ratios[index + 1] = (before + pair - fraction) as f32;
        Ok(applied)
    }
}

#[cfg(test)]
#[path = "workspace_grid_tests.rs"]
mod tests;
