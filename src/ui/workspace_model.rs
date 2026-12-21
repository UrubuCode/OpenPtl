//! What a workspace holds: tabs, blocks and the two formats a tab can have.
//!
//! A tab is either a **grid** (a split tree, `libs::workspace_grid`) or a **free**
//! canvas. The geometry of the free format lives in `Block::free` and exists
//! only there: in grid mode a block has no coordinates, its place is a leaf of
//! the tree and the rectangle is computed from the area on demand. So the list
//! order of `Tab::blocks` means z-order in a free tab and nothing in a grid.
//!
//! Pure Rust, no Slint window: everything here is testable.

use super::BlockKind;
use crate::libs::workspace_grid::{Edge, Grid, Layout, Placement, Rect};
use crate::libs::workspace_grid_zone::edge_at;

/// Minimum size of a free block. Below this the header does not fit and the
/// little window stops being usable.
pub(super) const MIN_WIDTH: f32 = 260.0;
pub(super) const MIN_HEIGHT: f32 = 160.0;

/// The area assumed until the interface reports the real one.
///
/// `Grid::insert` needs an area to decide whether a cell fits, and the canvas
/// is (0, 0) until the workspace page has been laid out - which may be after
/// the first blocks opened, for instance an AI connection arriving while
/// another section is on screen. Queueing instead would leave a connection
/// with no block, and `agent_blocks` cuts those. The tree does not depend on
/// the size, and a cell that turns out smaller is shown as cramped, so a wrong
/// guess costs a warning and never a refused block.
const FALLBACK_AREA: (i32, i32) = (1280, 720);

/// Geometry of a block on a free canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Free {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) minimized: bool,
    /// Previous rectangle, when maximized: without storing it, leaving full
    /// mode would have to invent a size and the block would never go back to
    /// where it was.
    pub(super) restore: Option<(f32, f32, f32, f32)>,
}

impl Free {
    /// The nth block of a cascade from the corner: blocks stacked at exactly
    /// the same point look like one, and the user does not notice that the
    /// second session opened.
    pub(super) fn cascade(index: usize) -> Self {
        let offset = (index % 6) as f32 * 28.0;
        Self {
            x: 32.0 + offset,
            y: 32.0 + offset,
            width: 720.0,
            height: 420.0,
            minimized: false,
            restore: None,
        }
    }

    /// The rectangle a grid cell had, kept when a tab leaves the grid.
    fn from_cell(rect: &Rect) -> Self {
        Self {
            x: rect.x as f32,
            y: rect.y as f32,
            width: (rect.width as f32).max(MIN_WIDTH),
            height: (rect.height as f32).max(MIN_HEIGHT),
            minimized: false,
            restore: None,
        }
    }
}

pub(super) struct Block {
    pub(super) id: String,
    pub(super) kind: BlockKind,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) session: String,
    /// The saved connection this block came from. Empty for a block with no
    /// connection behind it (an AI screen).
    pub(super) connection: String,
    /// The connection's saved name, which names the tab. Empty for a block with
    /// no connection (an AI screen), whose tab falls back to `title`.
    pub(super) name: String,
    /// 1 for the first block of that name in the tab, then 2, 3... Given when
    /// the block joins and kept: closing `prod` does not rename `prod (2)`.
    pub(super) ordinal: u32,
    /// `Some` in a free tab, `None` in a grid.
    pub(super) free: Option<Free>,
}

impl Block {
    pub(super) fn new(
        id: String,
        kind: BlockKind,
        title: &str,
        session: &str,
        connection: &str,
    ) -> Self {
        Self {
            id,
            kind,
            title: title.to_string(),
            // No subtitle: the coloured dot in the bar already says the type,
            // and the text competed with the title for the same narrow line.
            subtitle: String::new(),
            session: session.to_string(),
            connection: connection.to_string(),
            name: String::new(),
            ordinal: 1,
            free: None,
        }
    }

    /// Sets the saved name of the connection, which names the tab.
    pub(super) fn named(mut self, name: &str) -> Self {
        self.name = name.to_string();
        self
    }

    /// Only a free block can be rolled up.
    pub(super) fn minimized(&self) -> bool {
        self.free.is_some_and(|free| free.minimized)
    }
}

pub(super) enum Format {
    /// The leaves are block ids.
    Grid(Grid),
    Free,
}

pub(super) struct Tab {
    pub(super) id: String,
    pub(super) blocks: Vec<Block>,
    pub(super) format: Format,
    /// Fixed when the tab is created, so `Workspace (3)` stays that when the
    /// ones before it close. 0 for a tab nobody numbered (tests).
    pub(super) number: u32,
    /// Its group on the title bar is folded: the header shows, the blocks do not.
    pub(super) collapsed: bool,
}

impl Tab {
    pub(super) fn new(id: String, grid: bool) -> Self {
        let format = if grid {
            Format::Grid(Grid::new())
        } else {
            Format::Free
        };
        Self {
            id,
            blocks: Vec::new(),
            format,
            number: 0,
            collapsed: false,
        }
    }

    pub(super) fn is_grid(&self) -> bool {
        matches!(self.format, Format::Grid(_))
    }

    /// Puts a block in the tab. A grid that has no cell left gives the block
    /// back: it is never dropped, the caller opens it in a workspace of its own.
    /// The refused block comes back boxed: it is given back so the caller can
    /// put it somewhere -- never dropped -- and a `Block` inline in every `Ok`
    /// would make the common case carry the rare one.
    pub(super) fn add(&mut self, mut block: Block, area: (i32, i32)) -> Result<(), Box<Block>> {
        block.ordinal = super::workspace_names::next_ordinal(&self.blocks, &block);
        match &mut self.format {
            Format::Grid(grid) => {
                // A duplicate id cannot happen (ids are minted here); if it
                // ever did, the block still has to go somewhere.
                if !matches!(grid.insert(&block.id, None, area), Ok(Placement::Placed)) {
                    return Err(Box::new(block));
                }
                block.free = None;
            }
            Format::Free => block.free = Some(Free::cascade(self.blocks.len())),
        }
        self.blocks.push(block);
        Ok(())
    }

    /// Removes a block from the list and, in a grid, from the tree: its
    /// neighbours take the space.
    pub(super) fn remove(&mut self, id: &str) -> Option<Block> {
        let index = self.blocks.iter().position(|block| block.id == id)?;
        if let Format::Grid(grid) = &mut self.format {
            grid.remove(id);
        }
        Some(self.blocks.remove(index))
    }

    /// Removes every block of these sessions.
    pub(super) fn remove_sessions(&mut self, sessions: &[String]) {
        let ids: Vec<String> = self
            .blocks
            .iter()
            .filter(|block| sessions.contains(&block.session))
            .map(|block| block.id.clone())
            .collect();
        for id in ids {
            self.remove(&id);
        }
    }

    /// Cells and dividers of a grid tab; empty for a free one.
    ///
    /// The dividers are computed here and nobody draws them yet: see
    /// `workspace_grid_flow`.
    pub(super) fn cells(&self, area: (i32, i32)) -> Layout {
        match &self.format {
            Format::Grid(grid) => grid.layout(area.0, area.1),
            Format::Free => Layout::default(),
        }
    }

    /// The cell under a point and the part of it the point is over.
    pub(super) fn zone_at(
        &self,
        area: (i32, i32),
        x: f32,
        y: f32,
    ) -> Option<(String, Option<Edge>)> {
        let layout = self.cells(area);
        let cell = layout.cells.iter().find(|cell| {
            let r = cell.rect;
            x >= r.x as f32
                && x < (r.x + r.width) as f32
                && y >= r.y as f32
                && y < (r.y + r.height) as f32
        })?;
        Some((cell.block.clone(), edge_at(cell.rect, x, y)))
    }

    /// Whether `block` can be dropped on that side of `target` without leaving
    /// a cell under the minimum. Nothing changes.
    pub(super) fn can_relocate(
        &self,
        block: &str,
        target: &str,
        edge: Edge,
        area: (i32, i32),
    ) -> bool {
        match &self.format {
            Format::Grid(grid) => grid
                .clone()
                .relocate_edge(block, target, edge, area)
                .is_ok(),
            Format::Free => false,
        }
    }

    /// Takes `block` out of its cell and splits `target` with it. Returns
    /// whether anything changed; on a refusal the grid is untouched.
    pub(super) fn relocate(
        &mut self,
        block: &str,
        target: &str,
        edge: Edge,
        area: (i32, i32),
    ) -> bool {
        match &mut self.format {
            Format::Grid(grid) => {
                block != target && grid.relocate_edge(block, target, edge, area).is_ok()
            }
            Format::Free => false,
        }
    }

    /// Exchanges the cells of two blocks. Returns whether anything changed.
    pub(super) fn swap(&mut self, a: &str, b: &str) -> bool {
        match &mut self.format {
            Format::Grid(grid) => a != b && grid.swap(a, b).is_ok(),
            Format::Free => false,
        }
    }

    /// Changes the format without closing anything. Blocks that find no cell
    /// when entering a grid come back, in reading order, for the caller to
    /// open in a workspace of their own.
    pub(super) fn set_format(&mut self, grid: bool, area: (i32, i32)) -> Vec<Block> {
        if grid == self.is_grid() {
            return Vec::new();
        }
        if grid {
            self.enter_grid(area)
        } else {
            self.leave_grid(area);
            Vec::new()
        }
    }

    /// Free to grid: the blocks enter the table in reading order of where
    /// they were on the canvas, not in z-order, which is arbitrary here.
    fn enter_grid(&mut self, area: (i32, i32)) -> Vec<Block> {
        let mut blocks = std::mem::take(&mut self.blocks);
        let position = |block: &Block| {
            block.free.map_or((0, 0), |free| {
                (free.y.round() as i32, free.x.round() as i32)
            })
        };
        blocks.sort_by_key(position);
        self.format = Format::Grid(Grid::new());
        let mut overflow = Vec::new();
        for block in blocks {
            if let Err(block) = self.add(block, area) {
                let block = *block;
                overflow.push(block);
            }
        }
        overflow
    }

    /// Grid to free: each block keeps the rectangle of the cell it had.
    fn leave_grid(&mut self, area: (i32, i32)) {
        let layout = self.cells(area);
        for (index, block) in self.blocks.iter_mut().enumerate() {
            let cell = layout.cells.iter().find(|cell| cell.block == block.id);
            block.free =
                Some(cell.map_or_else(|| Free::cascade(index), |c| Free::from_cell(&c.rect)));
        }
        self.format = Format::Free;
    }
}

/// A block being dragged by its bar. Only in memory, only during the gesture.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Drag {
    pub(super) block: String,
    /// The block whose cell is under the pointer, if any.
    pub(super) target: Option<String>,
    /// Which side of the target the pointer is on; `None` is its middle, which
    /// swaps. Only meaningful with a target.
    pub(super) edge: Option<Edge>,
    /// Dropping on that edge would leave a cell too small, so the drop does
    /// nothing; the view says so while the button is held.
    pub(super) refused: bool,
}

#[derive(Default)]
pub(super) struct Workspaces {
    pub(super) tabs: Vec<Tab>,
    pub(super) active: String,
    /// Block in focus. Kept apart from the drawing order so that focusing does
    /// not need to reorder the list during a gesture.
    pub(super) focused: Option<String>,
    /// Usable size of the canvas, reported by the interface.
    pub(super) canvas: (f32, f32),
    pub(super) drag: Option<Drag>,
    next_id: u32,
    tab_serial: u32,
}

impl Workspaces {
    /// How many blocks, in any tab, are a view of this session.
    pub(super) fn references(&self, session: &str) -> usize {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.blocks)
            .filter(|block| block.session == session)
            .count()
    }

    /// The number a new tab is known by: one past the last ever given.
    pub(super) fn next_tab_number(&mut self) -> u32 {
        self.tab_serial += 1;
        self.tab_serial
    }

    pub(super) fn next_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    /// The area grids are laid out in: the reported canvas, or the fallback
    /// while the interface has not reported one.
    pub(super) fn area(&self) -> (i32, i32) {
        let (width, height) = self.canvas;
        if width < 1.0 || height < 1.0 {
            return FALLBACK_AREA;
        }
        (width as i32, height as i32)
    }
}

#[cfg(test)]
#[path = "workspace_model_tests.rs"]
mod tests;
