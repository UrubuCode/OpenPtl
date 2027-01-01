//! What the interface holds: a renderer, a shadow of what it last painted and
//! the pixels, so an output burst repaints only what really changed.
//!
//! Three layers decide how much work a frame costs, and they are independent:
//!
//! 1. The emulator's damage (see `terminal_screen`) bounds which cells are
//!    *re-read* from the terminal.
//! 2. The shadow below bounds which rows are *re-rasterised*: a cell the
//!    terminal reports as damaged but that is equal to what was painted costs
//!    one comparison.
//! 3. [`Surface::paint`] returns `None` when nothing differs, so the caller
//!    neither uploads nor redraws.
//!
//! A full repaint happens on: the first paint; a font or size change
//! ([`Surface::set_font`], because every cell is a different size and the
//! glyph caches are dropped); a theme change (every colour and the coverage
//! curve may differ); a change of grid size (the buffer has another shape).
//! A scrollback offset change needs no special case here: the adapter fills
//! the screen from the shifted window, so most rows differ and the diff finds
//! them.

use std::panic::{catch_unwind, AssertUnwindSafe};

use super::{Cell, Cursor, Fonts, Metrics, Renderer, Screen, Theme};

/// Pixels of one painted frame, borrowed from the surface's retained buffer.
pub struct Frame<'a> {
    /// RGBA8, row-major, opaque.
    pub rgba: &'a [u8],
    pub width: u32,
    pub height: u32,
}

/// Consecutive panics after which a surface stops painting. A reproducible
/// bug would otherwise burn a core at the frame rate for nothing.
const MAX_FAILURES: u32 = 3;

/// What went wrong with a surface, for whoever can tell the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The rasteriser panicked; the last picture stays and the next paint is
    /// complete.
    Panicked,
    /// It panicked repeatedly and is not tried again.
    Halted,
}

impl Failure {
    /// A fixed sentence: it names no cell content and no session data.
    pub fn message(self) -> &'static str {
        match self {
            Failure::Panicked => {
                "Terminal renderer failed while drawing a frame; the previous picture stays on screen"
            }
            Failure::Halted => {
                "Terminal renderer failed repeatedly and was stopped for this block"
            }
        }
    }
}

pub struct Surface {
    renderer: Renderer,
    metrics: Metrics,
    theme: Option<Theme>,
    /// Exactly what the pixels in `out` were painted from.
    shadow: Vec<Cell>,
    shadow_cursor: Option<Cursor>,
    cols: usize,
    rows: usize,
    out: Vec<u8>,
    /// Scratch, kept to avoid allocating per paint.
    band: Screen,
    band_out: Vec<u8>,
    repaint: Vec<bool>,
    /// Panics in a row; a successful paint resets it.
    failures: u32,
    /// Not yet read by [`Surface::take_failure`].
    unreported: Option<Failure>,
}

impl Surface {
    pub fn new(font: &str, size: f32) -> Self {
        let mut fonts = Fonts::new(font, size);
        let metrics = fonts.metrics();
        Surface {
            renderer: Renderer::new(fonts),
            metrics,
            theme: None,
            shadow: Vec::new(),
            shadow_cursor: None,
            cols: 0,
            rows: 0,
            out: Vec::new(),
            band: Screen::new(0, 0),
            band_out: Vec::new(),
            repaint: Vec::new(),
            failures: 0,
            unreported: None,
        }
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics
    }

    /// A zoom or a font change. Drops the glyph and shape caches, which were
    /// measured for the old face, and forces the next paint to be complete.
    pub fn set_font(&mut self, font: &str, size: f32) {
        let mut fonts = Fonts::new(font, size);
        self.metrics = fonts.metrics();
        self.renderer = Renderer::new(fonts);
        self.theme = None;
    }

    /// Rasterises if anything actually changed. `None` means the pixels are
    /// identical to last time, or that the rasteriser failed (see
    /// [`Surface::take_failure`]) and the previous picture should stay.
    ///
    /// A panic in here is caught: the screen comes from a remote server, and
    /// losing every open session to one bad frame is the worse outcome. It
    /// only works with `panic = "unwind"`.
    pub fn paint(&mut self, screen: &Screen, theme: &Theme) -> Option<Frame<'_>> {
        if self.is_halted() {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(|| self.rasterise(screen, theme))) {
            Ok(true) => self.failures = 0,
            Ok(false) => {
                self.failures = 0;
                return None;
            }
            Err(_) => {
                self.recover();
                return None;
            }
        }
        let (width, height) = self.metrics.pixel_size(screen.cols, screen.rows);
        Some(Frame {
            rgba: &self.out,
            width,
            height,
        })
    }

    /// The failure not yet reported, once. The caller tells the person.
    pub fn take_failure(&mut self) -> Option<Failure> {
        self.unreported.take()
    }

    /// Whether the surface gave up after repeated failures.
    pub fn is_halted(&self) -> bool {
        self.failures >= MAX_FAILURES
    }

    /// Returns whether pixels changed.
    fn rasterise(&mut self, screen: &Screen, theme: &Theme) -> bool {
        let full = self.theme.as_ref() != Some(theme)
            || screen.cols != self.cols
            || screen.rows != self.rows;
        if full {
            self.paint_full(screen, theme);
            true
        } else {
            self.paint_rows(screen, theme)
        }
    }

    /// After a panic `out`, the shadow and the scratch may be half written:
    /// forget all of it, so the next paint is complete and trusts nothing.
    fn recover(&mut self) {
        self.theme = None;
        self.shadow.clear();
        self.shadow_cursor = None;
        self.cols = 0;
        self.rows = 0;
        self.band.cells.clear();
        self.failures += 1;
        // The first failure is always reported; after that only the halt.
        if self.failures == 1 {
            self.unreported = Some(Failure::Panicked);
        } else if self.failures >= MAX_FAILURES {
            self.unreported = Some(Failure::Halted);
        }
    }

    /// The grid cell under a pixel, as `(col, row)`, clamped to the grid last
    /// painted. Uses the same whole-pixel cell size the rasteriser draws with.
    pub fn hit(&self, x: f32, y: f32) -> (usize, usize) {
        let cell = |p: f32, size: u32, count: usize| {
            let i = (p.max(0.0) / size as f32) as usize;
            i.min(count.saturating_sub(1))
        };
        (
            cell(x, self.metrics.cell_w, self.cols),
            cell(y, self.metrics.cell_h, self.rows),
        )
    }

    fn paint_full(&mut self, screen: &Screen, theme: &Theme) {
        self.renderer
            .render_into(screen, theme, &self.metrics, &mut self.out);
        self.shadow.clone_from(&screen.cells);
        self.shadow_cursor = visible(screen);
        self.theme = Some(*theme);
        self.cols = screen.cols;
        self.rows = screen.rows;
    }

    /// Returns whether any pixel was touched.
    fn paint_rows(&mut self, screen: &Screen, theme: &Theme) -> bool {
        let (cols, rows) = (screen.cols, screen.rows);
        self.repaint.clear();
        self.repaint.resize(rows, false);
        let mut any = false;
        for row in 0..rows {
            let span = row * cols..(row + 1) * cols;
            if screen.cells[span.clone()] != self.shadow[span] {
                self.repaint[row] = true;
                any = true;
            }
        }
        let cursor = visible(screen);
        if cursor != self.shadow_cursor {
            for c in [cursor, self.shadow_cursor].into_iter().flatten() {
                if c.row < rows {
                    self.repaint[c.row] = true;
                    any = true;
                }
            }
        }
        if !any {
            return false;
        }

        // A glyph can reach into the next row, so what a changed row drew
        // before and what it draws now both live in its neighbours too.
        let dirty = self.repaint.clone();
        for (row, changed) in dirty.into_iter().enumerate().take(rows) {
            if changed {
                self.repaint[row.saturating_sub(1)] = true;
                self.repaint[(row + 1).min(rows - 1)] = true;
            }
        }

        let mut row = 0;
        while row < rows {
            if !self.repaint[row] {
                row += 1;
                continue;
            }
            let first = row;
            while row < rows && self.repaint[row] {
                row += 1;
            }
            self.paint_band(screen, theme, first, row);
        }

        self.shadow.clone_from(&screen.cells);
        self.shadow_cursor = cursor;
        true
    }

    /// Re-renders rows `[first, end)` with one row of context either side, so
    /// glyphs that overhang a neighbour come out as they do in a full paint,
    /// and copies only the requested rows into the retained buffer.
    fn paint_band(&mut self, screen: &Screen, theme: &Theme, first: usize, end: usize) {
        let cols = screen.cols;
        let from = first.saturating_sub(1);
        let to = (end + 1).min(screen.rows);
        self.band.cols = cols;
        self.band.rows = to - from;
        self.band.cells.clear();
        self.band
            .cells
            .extend_from_slice(&screen.cells[from * cols..to * cols]);
        // `then` and not `then_some`: the latter evaluates its argument
        // BEFORE testing the condition, so `c.row - from` ran even for a
        // cursor above the band and underflowed. The guard was right; the
        // combinator was not.
        self.band.cursor = screen.cursor.and_then(|c| {
            (c.row >= from && c.row < to).then(|| Cursor {
                row: c.row - from,
                ..c
            })
        });
        self.renderer
            .render_into(&self.band, theme, &self.metrics, &mut self.band_out);

        let row_bytes = cols * self.metrics.cell_w as usize * 4;
        let ch = self.metrics.cell_h as usize;
        let src = (first - from) * ch * row_bytes;
        let dst = first * ch * row_bytes;
        let len = (end - first) * ch * row_bytes;
        self.out[dst..dst + len].copy_from_slice(&self.band_out[src..src + len]);
    }
}

fn visible(screen: &Screen) -> Option<Cursor> {
    screen.cursor.filter(|c| c.visible && c.row < screen.rows)
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
