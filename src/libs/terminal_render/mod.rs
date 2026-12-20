//! Our own terminal rasteriser: a description of a screen in, RGBA pixels out.
//!
//! Nothing here knows Slint or `alacritty_terminal`. A [`Screen`] is a plain
//! grid of [`Cell`]s that carries everything a cell has — both colours (table
//! or true), bold, dim, italic, inverse, hidden, strike, underline with its
//! kind and colour — plus the cursor and the interface's marks (selection,
//! search hit). [`Renderer::render`] returns `cols * cell_w` by `rows * cell_h`
//! pixels, RGBA8, row-major, opaque.
//!
//! Three decisions make it worth having:
//!
//! 1. **The coverage curve is ours** (`coverage`): contrast enhancement and a
//!    gamma step applied to glyph alpha before blending, so light text on a
//!    dark background keeps its ink. Strengths are parameters of the [`Theme`].
//! 2. **Cells are whole pixels and glyphs sit on the cell origin** (`fonts`):
//!    the advance is ignored, so rounding the cell costs no tracking.
//! 3. **Box drawing is geometry** (`art`, from `terminal_art`'s table): arms
//!    reach the cell edge exactly, so a frame has no seams.
//!
//! Draw order: backgrounds (merged into runs), glyphs, decorations, cursor.
//! The pass order is global, not per row, so a descender that reaches into the
//! next row is never wiped by that row's background.
//!
//! ## Cost
//!
//! One screen is `O(cells)` with no allocation per cell: resolved colours go
//! into a buffer the renderer keeps, shapes and masks are cached by character
//! (two hash reads per glyph cell), and the curve is a table lookup per pixel.
//! The only per-render allocation is the pixel buffer, which
//! [`Renderer::render_into`] lets the caller recycle. A cache miss shapes and
//! rasterises one character; a full 200x50 redraw of text already seen is
//! 10,000 cells of table reads and blends over roughly `cell_w * cell_h`
//! pixels each, worst case. Everything here is `Send`.

mod art;
mod canvas;
mod coverage;
mod decor;
mod fonts;
mod palette;
mod surface;
mod types;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::libs::terminal_art::{self, Shape};

use canvas::Canvas;
pub use coverage::{CoverageCurve, CoverageParams};
#[allow(unused_imports)]
pub use fonts::{Fonts, Mask};
use palette::Resolved;
#[allow(unused_imports)]
pub use surface::{Frame, Surface};
#[allow(unused_imports)]
pub use types::{
    Attrs, Cell, Color, Cursor, CursorShape, Marks, Metrics, Rgb, Screen, Theme, Underline,
};

pub struct Renderer {
    fonts: Fonts,
    curve: CoverageCurve,
    shapes: HashMap<char, Option<Shape>>,
    resolved: Vec<Resolved>,
}

impl Renderer {
    pub fn new(fonts: Fonts) -> Self {
        Renderer {
            fonts,
            curve: CoverageCurve::new(CoverageParams::default()),
            shapes: HashMap::new(),
            resolved: Vec::new(),
        }
    }

    pub fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }

    /// RGBA8 pixels for the screen.
    pub fn render(&mut self, screen: &Screen, theme: &Theme, metrics: &Metrics) -> Vec<u8> {
        let mut out = Vec::new();
        self.render_into(screen, theme, metrics, &mut out);
        out
    }

    /// As [`render`](Self::render), reusing the allocation of `out`.
    pub fn render_into(&mut self, screen: &Screen, theme: &Theme, m: &Metrics, out: &mut Vec<u8>) {
        if self.curve.params() != theme.coverage {
            self.curve = CoverageCurve::new(theme.coverage);
        }
        let (w, h) = m.pixel_size(screen.cols, screen.rows);
        let mut canvas = Canvas::new(std::mem::take(out), w, h, theme.background);

        let cursor = screen.cursor.filter(|c| c.visible && c.row < screen.rows);
        self.resolve_all(screen, theme, cursor);
        self.backgrounds(&mut canvas, screen, m);
        self.glyphs(&mut canvas, screen, m);
        self.decorations(&mut canvas, screen, theme, m);
        if let Some(cursor) = cursor {
            draw_cursor(&mut canvas, &cursor, screen, theme, m);
        }
        *out = canvas.data;
    }

    fn resolve_all(&mut self, screen: &Screen, theme: &Theme, cursor: Option<Cursor>) {
        self.resolved.clear();
        for row in 0..screen.rows {
            for col in 0..screen.cols {
                let cell = screen.cell(row, col);
                let block = cursor.is_some_and(|c| {
                    c.focused
                        && c.shape == CursorShape::Block
                        && c.row == row
                        && col >= c.col
                        && col < c.col + span(screen, &c)
                });
                self.resolved.push(palette::resolve(theme, cell, block));
            }
        }
    }

    fn backgrounds(&self, canvas: &mut Canvas, screen: &Screen, m: &Metrics) {
        let (cw, ch) = (m.cell_w as i32, m.cell_h as i32);
        for row in 0..screen.rows {
            let line = &self.resolved[row * screen.cols..(row + 1) * screen.cols];
            let mut start = 0;
            while start < line.len() {
                let bg = line[start].bg;
                let mut end = start + 1;
                while end < line.len() && line[end].bg == bg {
                    end += 1;
                }
                let y = row as i32 * ch;
                canvas.fill(start as i32 * cw, y, end as i32 * cw, y + ch, bg);
                start = end;
            }
        }
    }

    fn glyphs(&mut self, canvas: &mut Canvas, screen: &Screen, m: &Metrics) {
        let (cw, ch) = (m.cell_w as i32, m.cell_h as i32);
        for row in 0..screen.rows {
            for col in 0..screen.cols {
                let cell = screen.cell(row, col);
                if cell.width == 0 || cell.attrs.has(Attrs::HIDDEN) || cell.ch <= ' ' {
                    continue;
                }
                let fg = self.resolved[row * screen.cols + col].fg;
                let (x, y) = (col as i32 * cw, row as i32 * ch);

                let shape = self
                    .shapes
                    .entry(cell.ch)
                    .or_insert_with(|| terminal_art::shape(cell.ch));
                if let Some(shape) = shape.as_ref().filter(|_| cell.width == 1) {
                    art::paint(canvas, shape, x, y, m, fg);
                    continue;
                }

                let bold = cell.attrs.has(Attrs::BOLD);
                let italic = cell.attrs.has(Attrs::ITALIC);
                if let Some(mask) = self.fonts.glyph(cell.ch, bold, italic) {
                    let curve = self.curve.row(palette::lum(fg));
                    let oy = y + m.baseline as i32 - mask.top;
                    canvas.blend_mask(mask, x + mask.left, oy, fg, curve);
                }
            }
        }
    }

    fn decorations(&self, canvas: &mut Canvas, screen: &Screen, theme: &Theme, m: &Metrics) {
        let (cw, ch) = (m.cell_w as i32, m.cell_h as i32);
        for row in 0..screen.rows {
            for col in 0..screen.cols {
                let cell = screen.cell(row, col);
                let hidden = cell.attrs.has(Attrs::HIDDEN);
                let strike = cell.attrs.has(Attrs::STRIKE);
                if hidden || cell.width == 0 || (cell.underline == Underline::None && !strike) {
                    continue;
                }
                let fg = self.resolved[row * screen.cols + col].fg;
                let (x, y) = (col as i32 * cw, row as i32 * ch);
                let width = cw * cell.width as i32;
                let color = palette::underline_color(theme, cell, fg);
                decor::underline(canvas, cell.underline, x, y, width, m, color);
                if strike {
                    decor::strike(canvas, x, y, width, m, fg);
                }
            }
        }
    }
}

/// Underline and bar cursors, and the outline of an unfocused block. A focused
/// block was already painted as the cell's own colours.
fn draw_cursor(c: &mut Canvas, cur: &Cursor, screen: &Screen, theme: &Theme, m: &Metrics) {
    if cur.col >= screen.cols {
        return;
    }
    let (cw, ch) = (m.cell_w as i32, m.cell_h as i32);
    let cols = span(screen, cur) as i32;
    let (x, y) = (cur.col as i32 * cw, cur.row as i32 * ch);
    let (w, t) = (cw * cols, m.thickness as i32);
    let color = theme.cursor;
    match (cur.shape, cur.focused) {
        (CursorShape::Block, true) => {}
        (CursorShape::Block, false) => {
            c.fill(x, y, x + w, y + t, color);
            c.fill(x, y + ch - t, x + w, y + ch, color);
            c.fill(x, y, x + t, y + ch, color);
            c.fill(x + w - t, y, x + w, y + ch, color);
        }
        (CursorShape::Underline, _) => c.fill(x, y + ch - 2 * t, x + w, y + ch, color),
        (CursorShape::Bar, _) => c.fill(x, y, x + (cw / 8).max(t), y + ch, color),
    }
}

/// Columns the cursor covers: two on a wide character.
fn span(screen: &Screen, c: &Cursor) -> usize {
    if c.col < screen.cols {
        screen.cell(c.row, c.col).width.max(1) as usize
    } else {
        1
    }
}
