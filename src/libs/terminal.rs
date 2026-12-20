//! Terminal emulator: bytes from the SSH channel become a grid of cells.
//!
//! The heavy lifting belongs to `alacritty_terminal` — grid, scrollback, selection and
//! the escape sequences, which are many and full of edge cases. Here we only
//! feed the parser and translate the grid into what the interface draws.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};

use super::terminal_art;
use super::terminal_pointer::PointerState;
use super::terminal_search::SearchState;

/// Background of the search match the walk stands on.
const CURRENT_MATCH: (u8, u8, u8) = (255, 193, 7);

/// How many cells of one frame may be drawn as shapes. A shape is up to eight
/// rectangles, and a full-screen `btop` is mostly shapes: 2400 cells bounds the
/// worst case near twenty thousand elements, and past it the font draws the rest
/// as glyphs, which is merely softer.
const ART_CELLS_PER_FRAME: usize = 2400;

/// A run of text with the same colour and the same weight.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    /// Index in the 16-colour ANSI palette, `-1` for the default colour, `-2` to use the
    /// RGB beside it. The 256 cube and truecolor arrive already resolved to RGB.
    pub foreground: i32,
    pub background: i32,
    pub foreground_rgb: (u8, u8, u8),
    pub background_rgb: (u8, u8, u8),
    pub bold: bool,
    pub inverse: bool,
    /// How many cells the run occupies. The width comes from here and not from the text:
    /// a wide character takes two.
    pub cells: i32,
    /// The run is one character painted as a shape (box drawing, blocks, Braille)
    /// and not as text. Such a span never merges with its neighbours.
    pub art: bool,
}

/// A line of the grid.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub spans: Vec<Span>,
}

/// `alacritty_terminal` requires an event listener.
///
/// We ignore all of them on purpose, for now: OSC 52 writes to the clipboard
/// and the title report comes from the server — terminal output is hostile
/// input, and wiring that up without a policy is a known vector.
#[derive(Clone)]
pub(super) struct Silent;

impl EventListener for Silent {
    fn send_event(&self, _event: Event) {}
}

/// The grid of a session.
pub struct Emulator {
    pub(super) pointer: PointerState,
    pub(super) search: SearchState,
    pub(super) term: Term<Silent>,
    parser: Processor,
    /// What `screen_cached` last built; see `terminal_screen`.
    pub(super) shown: Option<super::terminal_screen::Shown>,
}

impl Emulator {
    pub fn new(cols: u16, rows: u16) -> Self {
        let size = TermSize {
            columns: cols.max(1) as usize,
            screen_lines: rows.max(1) as usize,
        };
        Self {
            pointer: PointerState::default(),
            search: SearchState::default(),
            term: Term::new(Config::default(), &size, Silent),
            parser: Processor::new(),
            shown: None,
        }
    }

    /// Feeds the parser with what arrived from the channel.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.search.invalidate();
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(TermSize {
            columns: cols.max(1) as usize,
            screen_lines: rows.max(1) as usize,
        });
        self.search.invalidate();
    }

    /// The visible grid, grouped into runs of the same style.
    ///
    /// Grouping here and not in the interface is what avoids one element per cell:
    /// a 200-column line typically becomes two or three runs.
    pub fn rows(&self) -> Vec<Row> {
        let grid = self.term.grid();
        let columns = grid.columns();
        let offset = grid.display_offset() as i32;
        let selected = self.selected_range();
        let found =
            self.search_visible(Line(-offset), Line(grid.screen_lines() as i32 - 1 - offset));
        let mut out = Vec::with_capacity(grid.screen_lines());
        // Shapes cost several elements a cell; past this the font draws the rest.
        let mut art_left = ART_CELLS_PER_FRAME;

        for line in 0..grid.screen_lines() {
            let mut spans: Vec<Span> = Vec::new();

            for column in 0..columns {
                let cell = &grid[Line(line as i32 - offset)][Column(column)];

                // The second half of a wide character is not drawn: it
                // only reserves the cell.
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }

                let point = Point::new(Line(line as i32 - offset), Column(column));
                let mut style = CellStyle::of(cell);
                // A search hit is the same inversion as a selection, and the
                // current one also borrows an amber for its background, since
                // an inverted cell shows the foreground colour behind it.
                if let Some((_, current)) = found.iter().find(|(hit, _)| hit.contains(&point)) {
                    style.inverse = !style.inverse;
                    if *current {
                        style.inverse = true;
                        style.foreground = -2;
                        style.foreground_rgb = CURRENT_MATCH;
                    }
                }
                // A selected cell is drawn inverted, which needs no extra field.
                if selected.is_some_and(|range| range.contains(point)) {
                    style.inverse = !style.inverse;
                }
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };

                let art = art_left > 0 && width == 1 && terminal_art::is_art(cell.c);
                art_left -= usize::from(art);

                match spans.last_mut() {
                    Some(last) if !art && !last.art && style.matches(last) => {
                        last.text.push(cell.c);
                        last.cells += width;
                    }
                    _ => spans.push(style.into_span(cell.c, width, art)),
                }
            }

            // Trailing space does not need to travel to the interface.
            if let Some(last) = spans.last_mut() {
                if last.text.chars().all(|ch| ch == ' ') && spans.len() > 1 {
                    spans.pop();
                }
            }

            out.push(Row { spans });
        }

        out
    }

    /// Where the cursor is, as (column, line).
    ///
    /// Did the remote program ask for bracketed paste?
    ///
    /// When it asks, the pasted content goes wrapped in `ESC[200~` and
    /// `ESC[201~`, and then the shell treats it as text instead of executing it.
    pub fn bracketed_paste(&self) -> bool {
        self.term
            .mode()
            .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
    }

    pub fn cursor(&self) -> (i32, i32) {
        let Point { line, column } = self.term.grid().cursor.point;
        (
            column.0 as i32,
            line.0 + self.term.grid().display_offset() as i32,
        )
    }
}

/// Size of the grid, as `alacritty_terminal` wants it.
struct TermSize {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

impl From<TermSize> for WindowSize {
    fn from(size: TermSize) -> Self {
        WindowSize {
            num_lines: size.screen_lines as u16,
            num_cols: size.columns as u16,
            cell_width: 1,
            cell_height: 1,
        }
    }
}

/// The style of a cell, already translated.
struct CellStyle {
    foreground: i32,
    background: i32,
    foreground_rgb: (u8, u8, u8),
    background_rgb: (u8, u8, u8),
    bold: bool,
    inverse: bool,
}

impl CellStyle {
    fn of(cell: &alacritty_terminal::term::cell::Cell) -> Self {
        let (foreground, foreground_rgb) = translate(cell.fg);
        let (background, background_rgb) = translate(cell.bg);
        Self {
            foreground,
            background,
            foreground_rgb,
            background_rgb,
            bold: cell.flags.contains(Flags::BOLD),
            inverse: cell.flags.contains(Flags::INVERSE),
        }
    }

    fn matches(&self, span: &Span) -> bool {
        span.foreground == self.foreground
            && span.background == self.background
            && span.foreground_rgb == self.foreground_rgb
            && span.background_rgb == self.background_rgb
            && span.bold == self.bold
            && span.inverse == self.inverse
    }

    fn into_span(self, first: char, cells: i32, art: bool) -> Span {
        Span {
            text: first.to_string(),
            foreground: self.foreground,
            background: self.background,
            foreground_rgb: self.foreground_rgb,
            background_rgb: self.background_rgb,
            bold: self.bold,
            inverse: self.inverse,
            cells,
            art,
        }
    }
}

/// Converts the alacritty colour to the (index, RGB) pair the interface uses.
///
/// The 16-colour palette stays as an index so the theme can choose the tones; the 256
/// cube and truecolor become RGB, because they do not fit in a 16-colour palette.
fn translate(color: Color) -> (i32, (u8, u8, u8)) {
    match color {
        Color::Named(named) => match named {
            NamedColor::Black => (0, (0, 0, 0)),
            NamedColor::Red => (1, (0, 0, 0)),
            NamedColor::Green => (2, (0, 0, 0)),
            NamedColor::Yellow => (3, (0, 0, 0)),
            NamedColor::Blue => (4, (0, 0, 0)),
            NamedColor::Magenta => (5, (0, 0, 0)),
            NamedColor::Cyan => (6, (0, 0, 0)),
            NamedColor::White => (7, (0, 0, 0)),
            NamedColor::BrightBlack => (8, (0, 0, 0)),
            NamedColor::BrightRed => (9, (0, 0, 0)),
            NamedColor::BrightGreen => (10, (0, 0, 0)),
            NamedColor::BrightYellow => (11, (0, 0, 0)),
            NamedColor::BrightBlue => (12, (0, 0, 0)),
            NamedColor::BrightMagenta => (13, (0, 0, 0)),
            NamedColor::BrightCyan => (14, (0, 0, 0)),
            NamedColor::BrightWhite => (15, (0, 0, 0)),
            _ => (-1, (0, 0, 0)),
        },
        Color::Spec(rgb) => (-2, (rgb.r, rgb.g, rgb.b)),
        Color::Indexed(index) if index < 16 => (index as i32, (0, 0, 0)),
        Color::Indexed(index) => {
            let rgb = xterm256(index);
            (-2, rgb)
        }
    }
}

/// The xterm 256-colour cube, resolved to RGB.
fn xterm256(index: u8) -> (u8, u8, u8) {
    match index {
        16..=231 => {
            let value = index - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (step(value / 36), step((value / 6) % 6), step(value % 6))
        }
        232..=255 => {
            let level = 8 + (index - 232) * 10;
            (level, level, level)
        }
        _ => (0, 0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(rows: &[Row]) -> String {
        rows.iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_string()
    }

    #[test]
    fn plain_text_reaches_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"ola mundo");
        assert!(text_of(&term.rows()).starts_with("ola mundo"));
    }

    /// A line break moves the cursor, it does not concatenate.
    #[test]
    fn a_newline_starts_another_row() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"primeira\r\nsegunda");

        let rows = term.rows();
        assert!(rows[0].spans[0].text.starts_with("primeira"));
        assert!(rows[1].spans[0].text.starts_with("segunda"));
    }

    /// A colour sequence becomes a separate run, with a palette index.
    #[test]
    fn a_color_escape_splits_the_line_into_spans() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"normal\x1b[31mvermelho\x1b[0m");

        let spans = &term.rows()[0].spans;
        assert!(spans.len() >= 2, "esperava varios trechos: {spans:?}");
        assert_eq!(spans[0].foreground, -1, "o primeiro usa a cor padrao");
        assert_eq!(spans[1].foreground, 1, "vermelho e o indice 1");
        assert_eq!(spans[1].text, "vermelho");
    }

    /// Truecolor does not fit in the 16-colour palette and arrives resolved to RGB.
    #[test]
    fn truecolor_arrives_as_rgb() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"\x1b[38;2;10;20;30mcor");

        let span = &term.rows()[0].spans[0];
        assert_eq!(span.foreground, -2, "-2 significa usar o RGB ao lado");
        assert_eq!(span.foreground_rgb, (10, 20, 30));
    }

    /// Bold is marked, so the interface chooses the weight.
    #[test]
    fn bold_is_reported() {
        let mut term = Emulator::new(20, 2);
        term.feed(b"\x1b[1mforte");
        assert!(term.rows()[0].spans[0].bold);
    }

    /// Clearing the screen really erases, and does not just scroll.
    #[test]
    fn clearing_the_screen_empties_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"sujeira");
        term.feed(b"\x1b[2J\x1b[H");
        assert_eq!(text_of(&term.rows()), "");
    }

    /// Resizing keeps the visible content.
    #[test]
    fn resizing_keeps_the_content() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"persistente");
        term.resize(40, 8);
        assert!(text_of(&term.rows()).contains("persistente"));
    }

    /// The cursor follows what was written.
    #[test]
    fn the_cursor_follows_the_text() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"abc");
        assert_eq!(term.cursor(), (3, 0));
    }
}
