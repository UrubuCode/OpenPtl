//! The adapter from the emulator to the rasteriser's [`Screen`].
//!
//! `Emulator::rows` feeds the older span-based renderer and throws most
//! attributes away. This one carries every one of them: both colours (kept as
//! table indices so the theme stays in charge), bold, dim, italic, inverse,
//! hidden, strike, the five underline kinds and their own colour, wide
//! characters, the selection and search marks, and the cursor with its shape
//! and its hidden mode.
//!
//! Two entry points:
//!
//! - [`Emulator::screen`] reads the whole window through `&self`. It is the
//!   simple, always-correct path.
//! - [`Emulator::screen_cached`] keeps the last screen and re-reads only what
//!   alacritty reports as damaged. Taking damage needs `&mut Term`, so it
//!   lives on the `&mut self` path rather than forcing interior mutability
//!   into `screen`; the cost of the full read is 10,000 cell copies and the
//!   cached one exists for the output burst, where it is a handful.
//!
//! alacritty's damage is per line with a left and a right column, finer than
//! xterm.js's one row interval. It does not know about the selection or the
//! search, which the interface changes: a different selection range, hit
//! list, scrollback offset or grid size therefore refreshes everything.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::search::Match;
use alacritty_terminal::term::{TermDamage, TermMode};
use alacritty_terminal::vte::ansi::{Color as TermColor, CursorShape as TermShape};

use super::terminal::Emulator;
use super::terminal_render::{
    Attrs, Cell, Color, Cursor, CursorShape, Marks, Rgb, Screen, Underline,
};

/// What `screen_cached` last produced, and what it was produced against.
pub struct Shown {
    screen: Screen,
    offset: usize,
    selection: Option<SelectionRange>,
    hits: Vec<(Match, bool)>,
}

/// The marks of the previous read: the search hits, each with whether it is
/// the focused one, and the selection range.
type Marked<'a> = (&'a Vec<(Match, bool)>, Option<SelectionRange>);

impl Emulator {
    /// The visible window, read whole, as the rasteriser wants it.
    ///
    /// The product uses [`screen_cached`](Self::screen_cached) instead: this
    /// one re-reads every cell and recomputes every mark, which is the cost
    /// the cache exists to avoid. It stays because the cached path is only
    /// correct if it agrees with a full read, and a test says so.
    #[cfg(test)]
    pub fn screen(&self) -> Screen {
        self.screen_focused(true)
    }

    #[cfg(test)]
    pub fn screen_focused(&self, focused: bool) -> Screen {
        let grid = self.term.grid();
        let cols = grid.columns();
        let mut screen = Screen::new(cols, grid.screen_lines());
        let offset = grid.display_offset();
        for row in 0..screen.rows {
            self.fill_row(&mut screen, row, offset, 0, cols - 1);
        }
        self.apply_marks(&mut screen, offset, None);
        screen.cursor = self.cursor_for(offset, focused);
        screen
    }

    /// As [`screen`](Self::screen), re-reading only damaged cells when the
    /// last screen is still valid. The reference stays valid until the next
    /// call.
    pub fn screen_cached(&mut self, focused: bool) -> &Screen {
        let (cols, rows, offset) = {
            let grid = self.term.grid();
            (grid.columns(), grid.screen_lines(), grid.display_offset())
        };
        let selection = self.selected_range();
        let hits = self.search_visible(
            Line(-(offset as i32)),
            Line(rows as i32 - 1 - offset as i32),
        );

        // Damage is consumed on every call, or it would pile up unseen.
        let mut lines: Vec<(usize, usize, usize)> = Vec::new();
        let full_damage = match self.term.damage() {
            TermDamage::Full => true,
            TermDamage::Partial(it) => {
                lines.extend(it.map(|b| (b.line, b.left, b.right)));
                false
            }
        };
        self.term.reset_damage();

        let still_valid = !full_damage
            && offset == 0
            && self.shown.as_ref().is_some_and(|s| {
                s.offset == offset
                    && s.screen.cols == cols
                    && s.screen.rows == rows
                    && s.selection == selection
                    && s.hits == hits
            });

        let mut screen = match self.shown.take() {
            Some(s) if still_valid => s.screen,
            _ => Screen::new(cols, rows),
        };
        if still_valid {
            for (line, left, right) in lines {
                if line < rows {
                    let right = (right + 1).min(cols - 1);
                    self.fill_row(&mut screen, line, offset, left.min(right), right);
                    self.mark_line(&mut screen, line, offset, &hits, selection);
                }
            }
        } else {
            for row in 0..rows {
                self.fill_row(&mut screen, row, offset, 0, cols - 1);
            }
            self.apply_marks(&mut screen, offset, Some((&hits, selection)));
        }
        screen.cursor = self.cursor_for(offset, focused);
        &self
            .shown
            .insert(Shown {
                screen,
                offset,
                selection,
                hits,
            })
            .screen
    }

    /// Copies columns `from..=to` of one viewport row, with no marks.
    fn fill_row(&self, screen: &mut Screen, row: usize, offset: usize, from: usize, to: usize) {
        let line = Line(row as i32 - offset as i32);
        let grid = self.term.grid();
        for col in from..=to {
            *screen.cell_mut(row, col) = convert(&grid[line][Column(col)]);
        }
    }

    /// What the marks were last time: the search hits, each with whether it
    /// is the focused one, and the selection. Passed in so a cached read does
    /// not go looking for them again.
    fn apply_marks(&self, screen: &mut Screen, offset: usize, known: Option<Marked<'_>>) {
        let (hits, selection) = match known {
            Some((h, s)) => (h.clone(), s),
            None => {
                let rows = screen.rows as i32;
                let off = offset as i32;
                (
                    self.search_visible(Line(-off), Line(rows - 1 - off)),
                    self.selected_range(),
                )
            }
        };
        for row in 0..screen.rows {
            self.mark_line(screen, row, offset, &hits, selection);
        }
    }

    /// Selection and search marks for one row. A hit is a linear range, so
    /// its columns on a line are the whole line unless it starts or ends there.
    fn mark_line(
        &self,
        screen: &mut Screen,
        row: usize,
        offset: usize,
        hits: &[(Match, bool)],
        selection: Option<SelectionRange>,
    ) {
        let line = Line(row as i32 - offset as i32);
        let cols = screen.cols;
        for (hit, current) in hits {
            let (start, end) = (hit.start(), hit.end());
            if line < start.line || line > end.line {
                continue;
            }
            let from = if line == start.line {
                start.column.0
            } else {
                0
            };
            let to = if line == end.line {
                end.column.0
            } else {
                cols - 1
            };
            let bit = if *current {
                Marks(Marks::SEARCH_HIT.0 | Marks::SEARCH_CURRENT.0)
            } else {
                Marks::SEARCH_HIT
            };
            for col in from..=to.min(cols - 1) {
                let cell = screen.cell_mut(row, col);
                cell.marks = Marks(cell.marks.0 | bit.0);
            }
        }
        if let Some(range) = selection {
            for col in 0..cols {
                if range.contains(Point::new(line, Column(col))) {
                    let cell = screen.cell_mut(row, col);
                    cell.marks = Marks(cell.marks.0 | Marks::SELECTED.0);
                }
            }
        }
    }

    fn cursor_for(&self, offset: usize, focused: bool) -> Option<Cursor> {
        let style = self.term.cursor_style();
        if !self.term.mode().contains(TermMode::SHOW_CURSOR) || style.shape == TermShape::Hidden {
            return None;
        }
        let point = self.term.grid().cursor.point;
        let row = point.line.0 + offset as i32;
        if row < 0 || row as usize >= self.term.grid().screen_lines() {
            return None;
        }
        Some(Cursor {
            row: row as usize,
            col: point.column.0,
            shape: match style.shape {
                TermShape::Underline => CursorShape::Underline,
                TermShape::Beam => CursorShape::Bar,
                _ => CursorShape::Block,
            },
            visible: true,
            // A hollow block is the terminal asking for the unfocused look.
            focused: focused && style.shape != TermShape::HollowBlock,
        })
    }
}

fn convert(cell: &TermCell) -> Cell {
    let f = cell.flags;
    let flag = |flag: Flags, bit: Attrs| if f.contains(flag) { bit.0 } else { 0 };
    let attrs = Attrs(
        flag(Flags::BOLD, Attrs::BOLD)
            | flag(Flags::DIM, Attrs::DIM)
            | flag(Flags::ITALIC, Attrs::ITALIC)
            | flag(Flags::INVERSE, Attrs::INVERSE)
            | flag(Flags::HIDDEN, Attrs::HIDDEN)
            | flag(Flags::STRIKEOUT, Attrs::STRIKE),
    );
    let underline = if f.contains(Flags::UNDERCURL) {
        Underline::Curly
    } else if f.contains(Flags::DOUBLE_UNDERLINE) {
        Underline::Double
    } else if f.contains(Flags::DOTTED_UNDERLINE) {
        Underline::Dotted
    } else if f.contains(Flags::DASHED_UNDERLINE) {
        Underline::Dashed
    } else if f.contains(Flags::UNDERLINE) {
        Underline::Single
    } else {
        Underline::None
    };
    let width = if f.contains(Flags::WIDE_CHAR_SPACER) {
        0
    } else if f.contains(Flags::WIDE_CHAR) {
        2
    } else {
        1
    };
    Cell {
        ch: cell.c,
        fg: color(cell.fg),
        bg: color(cell.bg),
        attrs,
        underline,
        underline_color: cell.underline_color().map(color),
        width,
        marks: Marks::default(),
    }
}

/// Table colours stay indices; only a true colour becomes RGB.
fn color(c: TermColor) -> Color {
    match c {
        TermColor::Named(n) => match n as u16 {
            i @ 0..=15 => Color::Indexed(i as u8),
            // The `Dim*` names are the eight base colours, dimmed by the renderer.
            i @ 259..=266 => Color::Indexed((i - 259) as u8),
            _ => Color::Default,
        },
        TermColor::Indexed(i) => Color::Indexed(i),
        TermColor::Spec(rgb) => Color::Rgb(Rgb(rgb.r, rgb.g, rgb.b)),
    }
}

#[cfg(test)]
#[path = "terminal_screen_tests.rs"]
mod tests;
