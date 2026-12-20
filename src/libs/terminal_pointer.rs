//! Mouse interaction with the grid: selection, copy and scrollback.
//!
//! The selection is `alacritty_terminal`'s own, addressed by cell, so it survives
//! scrolling and resizing the way the grid does. Nothing here talks to the remote
//! application: clicks never leave the machine (xterm mouse reporting is not
//! implemented, so `vim` and `htop` do not receive them).

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};

use super::terminal::Emulator;

/// What the pointer did, in cells of the visible grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// Button down. `clicks` is 1, 2 or 3: character drag, word, line.
    Press { col: i32, row: i32, clicks: u8 },
    /// The pointer moved with the button held.
    Drag { col: i32, row: i32 },
    /// Button released: a drag becomes the copied text.
    Release,
    /// Wheel: positive goes back into the history.
    Scroll(i32),
    /// Back to the live screen, as typing does.
    Bottom,
    /// The selected text, for the copy shortcut.
    Copy,
    /// Drop the selection.
    Clear,
}

/// What the interface has to do after a [`Pointer`] event.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The grid looks different and has to be drawn again.
    pub redraw: bool,
    /// Text for the clipboard.
    pub copy: Option<String>,
}

/// The gesture in progress.
#[derive(Default)]
pub struct PointerState {
    origin: Option<(Point, SelectionType)>,
    /// Did the pointer leave the cell it pressed? A plain click selects nothing.
    moved: bool,
}

impl Emulator {
    /// The selected range, in grid coordinates.
    pub(super) fn selected_range(&self) -> Option<SelectionRange> {
        self.term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&self.term))
    }

    /// Applies a pointer event.
    pub fn pointer(&mut self, event: Pointer) -> Outcome {
        match event {
            Pointer::Press { col, row, clicks } => {
                let kind = match clicks {
                    0 | 1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                let point = self.cell(col, row);
                self.pointer.origin = Some((point, kind));
                self.pointer.moved = clicks > 1;
                self.term.selection = Some(Selection::new(kind, point, Side::Left));
                Outcome {
                    redraw: true,
                    copy: None,
                }
            }
            Pointer::Drag { col, row } => self.drag(col, row),
            Pointer::Release => self.release(),
            Pointer::Scroll(lines) => {
                let before = self.term.grid().display_offset();
                self.term.scroll_display(Scroll::Delta(lines));
                Outcome {
                    redraw: before != self.term.grid().display_offset(),
                    copy: None,
                }
            }
            Pointer::Bottom => {
                let before = self.term.grid().display_offset();
                self.term.scroll_display(Scroll::Bottom);
                Outcome {
                    redraw: before != 0,
                    copy: None,
                }
            }
            Pointer::Copy => Outcome {
                redraw: false,
                copy: self.selected_text(),
            },
            Pointer::Clear => {
                let had = self.term.selection.take().is_some();
                Outcome {
                    redraw: had,
                    copy: None,
                }
            }
        }
    }

    fn drag(&mut self, col: i32, row: i32) -> Outcome {
        let Some((origin, kind)) = self.pointer.origin else {
            return Outcome::default();
        };
        let point = self.cell(col, row);
        if point != origin {
            self.pointer.moved = true;
        }
        // Both ends are inclusive: going forward the first cell is taken from its left
        // edge and the last from its right edge, and backwards the other way round.
        let forward = point >= origin;
        let (start_side, end_side) = if forward {
            (Side::Left, Side::Right)
        } else {
            (Side::Right, Side::Left)
        };
        let mut selection = Selection::new(kind, origin, start_side);
        selection.update(point, end_side);
        self.term.selection = Some(selection);
        Outcome {
            redraw: true,
            copy: None,
        }
    }

    fn release(&mut self) -> Outcome {
        let Some((_, kind)) = self.pointer.origin.take() else {
            return Outcome::default();
        };
        // A click that did not move is not a one-cell selection.
        if kind == SelectionType::Simple && !self.pointer.moved {
            self.term.selection = None;
            return Outcome {
                redraw: true,
                copy: None,
            };
        }
        Outcome {
            redraw: false,
            copy: self.selected_text(),
        }
    }

    fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.trim().is_empty())
    }

    /// A viewport cell as a grid point, clamped inside the grid and shifted by the
    /// scrollback offset.
    fn cell(&self, col: i32, row: i32) -> Point {
        let grid = self.term.grid();
        let col = col.clamp(0, grid.columns() as i32 - 1) as usize;
        let row = row.clamp(0, grid.screen_lines() as i32 - 1);
        Point::new(Line(row - grid.display_offset() as i32), Column(col))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::terminal_render::Marks;

    fn drag(term: &mut Emulator, from: (i32, i32), to: (i32, i32)) -> Outcome {
        term.pointer(Pointer::Press {
            col: from.0,
            row: from.1,
            clicks: 1,
        });
        term.pointer(Pointer::Drag {
            col: to.0,
            row: to.1,
        });
        term.pointer(Pointer::Release)
    }

    #[test]
    fn dragging_copies_the_cells_inclusive_of_both_ends() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"hello world");
        assert_eq!(
            drag(&mut term, (0, 0), (4, 0)).copy.as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn dragging_backwards_selects_the_same_cells() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"hello world");
        assert_eq!(
            drag(&mut term, (4, 0), (0, 0)).copy.as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn a_plain_click_selects_nothing() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"hello");
        term.pointer(Pointer::Press {
            col: 1,
            row: 0,
            clicks: 1,
        });
        assert_eq!(term.pointer(Pointer::Release).copy, None);
        assert!(term.selected_range().is_none());
    }

    #[test]
    fn a_double_click_selects_a_word_and_a_triple_a_line() {
        let mut term = Emulator::new(30, 3);
        term.feed(b"one two three");
        term.pointer(Pointer::Press {
            col: 5,
            row: 0,
            clicks: 2,
        });
        assert_eq!(term.pointer(Pointer::Release).copy.as_deref(), Some("two"));
        term.pointer(Pointer::Press {
            col: 5,
            row: 0,
            clicks: 3,
        });
        let copied = term.pointer(Pointer::Release).copy.unwrap();
        assert_eq!(copied.trim_end(), "one two three");
    }

    #[test]
    fn a_selection_is_drawn_inverted() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"hello world");
        term.pointer(Pointer::Press {
            col: 0,
            row: 0,
            clicks: 1,
        });
        term.pointer(Pointer::Drag { col: 4, row: 0 });
        let screen = term.screen();
        assert!((0..5).all(|col| screen.cell(0, col).marks.has(Marks::SELECTED)));
        assert!(!screen.cell(0, 5).marks.has(Marks::SELECTED));
    }

    #[test]
    fn the_wheel_walks_the_scrollback_and_typing_returns() {
        let mut term = Emulator::new(10, 2);
        term.feed(b"one\r\ntwo\r\nthree\r\nfour");
        assert!(term.pointer(Pointer::Scroll(2)).redraw);
        assert!(term.screen().lines()[0].starts_with("one"));
        assert!(term.pointer(Pointer::Bottom).redraw);
        assert!(term.screen().lines()[0].starts_with("three"));
        assert!(!term.pointer(Pointer::Bottom).redraw);
    }

    #[test]
    fn a_drag_outside_the_grid_is_clamped() {
        let mut term = Emulator::new(10, 2);
        term.feed(b"abcdef");
        assert_eq!(
            drag(&mut term, (2, 0), (500, -3)).copy.as_deref(),
            Some("cdef")
        );
    }
}
