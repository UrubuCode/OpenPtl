//! Terminal emulator: bytes from the SSH channel become a grid of cells.
//!
//! The heavy lifting belongs to `alacritty_terminal` — grid, scrollback, selection and
//! the escape sequences, which are many and full of edge cases. Here we only
//! feed the parser and translate the grid into what the interface draws.

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

use super::terminal_pointer::PointerState;
use super::terminal_search::SearchState;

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

/// alacritty's `MIN_COLUMNS` (`term/mod.rs`); one column breaks its arithmetic.
const MIN_COLS: u16 = 2;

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
            columns: cols.max(MIN_COLS) as usize,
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

    /// When the pending synchronized update (DEC mode 2026) expires, if one is open.
    ///
    /// `vte` withholds every byte after `ESC[?2026h` and never checks the clock
    /// itself: only the caller can end the update. A server that sends the begin
    /// sequence and not the end one would freeze the session for good, so the
    /// read loop sleeps until this instant and then calls `expire_sync`.
    pub fn sync_deadline(&self) -> Option<std::time::Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Ends the synchronized update if its deadline is at or before `now`.
    /// Returns whether anything was flushed to the grid.
    pub fn expire_sync(&mut self, now: std::time::Instant) -> bool {
        match self.sync_deadline() {
            Some(deadline) if deadline <= now => {
                self.parser.stop_sync(&mut self.term);
                self.search.invalidate();
                true
            }
            _ => false,
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(TermSize {
            columns: cols.max(MIN_COLS) as usize,
            screen_lines: rows.max(1) as usize,
        });
        self.search.invalidate();
    }

    /// Did the remote program ask for bracketed paste?
    ///
    /// When it asks, the pasted content goes wrapped in `ESC[200~` and
    /// `ESC[201~`, and then the shell treats it as text instead of executing it.
    /// The terminal modes the program has set: which mouse reporting it
    /// asked for, whether it is on the alternate screen, and so on.
    pub fn mode(&self) -> alacritty_terminal::term::TermMode {
        *self.term.mode()
    }

    /// One screen less a line: how far Shift+PageUp moves the history.
    pub fn page_lines(&self) -> i32 {
        (self.term.screen_lines().saturating_sub(1)).max(1) as i32
    }

    pub fn bracketed_paste(&self) -> bool {
        self.term
            .mode()
            .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::terminal_render::{Attrs, Color, Rgb};

    fn text_of(term: &Emulator) -> String {
        term.screen().lines().join("\n").trim_end().to_string()
    }

    #[test]
    fn plain_text_reaches_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"ola mundo");
        assert!(text_of(&term).starts_with("ola mundo"));
    }

    /// A line break moves the cursor, it does not concatenate.
    #[test]
    fn a_newline_starts_another_row() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"primeira\r\nsegunda");

        let lines = term.screen().lines();
        assert!(lines[0].starts_with("primeira"));
        assert!(lines[1].starts_with("segunda"));
    }

    /// A colour sequence reaches the cell as a palette index.
    #[test]
    fn a_color_escape_reaches_the_cell() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"normal\x1b[31mvermelho\x1b[0m");

        let screen = term.screen();
        assert_eq!(screen.cell(0, 0).fg, Color::Default);
        assert_eq!(screen.cell(0, 6).fg, Color::Indexed(1), "red is index 1");
    }

    /// Truecolor does not fit in the 16-colour palette and stays RGB.
    #[test]
    fn truecolor_arrives_as_rgb() {
        let mut term = Emulator::new(40, 2);
        term.feed(b"\x1b[38;2;10;20;30mcor");
        assert_eq!(term.screen().cell(0, 0).fg, Color::Rgb(Rgb(10, 20, 30)));
    }

    #[test]
    fn bold_is_reported() {
        let mut term = Emulator::new(20, 2);
        term.feed(b"\x1b[1mforte");
        assert!(term.screen().cell(0, 0).attrs.has(Attrs::BOLD));
    }

    /// Clearing the screen really erases, and does not just scroll.
    #[test]
    fn clearing_the_screen_empties_the_grid() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"sujeira");
        term.feed(b"\x1b[2J\x1b[H");
        assert_eq!(text_of(&term), "");
    }

    /// Resizing keeps the visible content.
    #[test]
    fn resizing_keeps_the_content() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"persistente");
        term.resize(40, 8);
        assert!(text_of(&term).contains("persistente"));
    }

    /// A server that opens a synchronized update and never closes it must not
    /// freeze the session: once the deadline passes the withheld bytes show.
    #[test]
    fn an_unterminated_synchronized_update_expires() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"\x1b[?2026hhidden");
        assert!(!text_of(&term).contains("hidden"));
        let deadline = term.sync_deadline().expect("a pending deadline");
        assert!(!term.expire_sync(deadline - std::time::Duration::from_millis(1)));
        assert!(!text_of(&term).contains("hidden"));
        assert!(term.expire_sync(deadline));
        assert!(text_of(&term).contains("hidden"));
        assert!(term.sync_deadline().is_none());
        term.feed(b"\r\nafter");
        assert!(text_of(&term).contains("after"));
    }

    /// The cursor follows what was written.
    #[test]
    fn the_cursor_follows_the_text() {
        let mut term = Emulator::new(20, 4);
        term.feed(b"abc");
        let cursor = term.screen().cursor.expect("a cursor");
        assert_eq!((cursor.col, cursor.row), (3, 0));
    }
}
