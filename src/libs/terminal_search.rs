//! Searching the scrollback.
//!
//! The scan is `alacritty_terminal`'s own `RegexSearch`: DFAs built to walk
//! the grid across wrapped lines and wide characters, which is the part that
//! is easy to get subtly wrong. The user types text, not a pattern, so the
//! query is escaped before it reaches the engine. Its smart case applies:
//! a query with no capital letter ignores case.
//!
//! A match is drawn through the selection mechanism in `Emulator::rows`
//! (inverted cells), and the current one is the same inversion in amber.
//! There is no extra field on the span.

use std::cell::RefCell;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};

use super::terminal::Emulator;

/// Enough to be useless to walk through one by one, and bounded so a query
/// like `e` over a full scrollback does not build an enormous list.
const MAX_MATCHES: usize = 5_000;

/// Where the walk stands, for the "3 of 17" the interface shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchStatus {
    /// 1-based; zero when there is no match.
    pub current: usize,
    pub total: usize,
}

#[derive(Default)]
pub struct SearchState {
    inner: RefCell<Inner>,
}

#[derive(Default)]
struct Inner {
    query: String,
    /// In grid order, oldest first.
    matches: Vec<Match>,
    current: Option<usize>,
    /// New output arrived since `matches` was computed.
    stale: bool,
    /// History length when `matches` was computed: new lines push the old
    /// ones up, and the current match has to be followed through that.
    history: usize,
}

impl SearchState {
    /// Output arrived or the size changed: the list is recomputed when next read.
    pub(super) fn invalidate(&self) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.stale = !inner.query.is_empty();
        }
    }
}

/// Makes a typed query literal.
fn escape(query: &str) -> String {
    let mut out = String::with_capacity(query.len() * 2);
    for ch in query.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

impl Emulator {
    /// Starts or changes the search. The first match is the one nearest to
    /// the top of what is on screen, so typing does not throw the view away.
    pub fn search_set(&mut self, query: &str) -> SearchStatus {
        {
            let mut inner = self.search.inner.borrow_mut();
            inner.query = query.to_owned();
            inner.stale = true;
            inner.current = None;
        }
        self.search_refresh();

        let top = Point::new(Line(-(self.term.grid().display_offset() as i32)), Column(0));
        let target = {
            let mut inner = self.search.inner.borrow_mut();
            let first = inner
                .matches
                .iter()
                .position(|found| *found.start() >= top)
                .or(inner.matches.len().checked_sub(1));
            inner.current = first;
            first.map(|index| inner.matches[index].start().line)
        };
        if let Some(line) = target {
            self.reveal(line);
        }
        self.search_status()
    }

    /// Moves to the next match going down, or the previous going up,
    /// wrapping at the ends.
    pub fn search_step(&mut self, forward: bool) -> SearchStatus {
        self.search_refresh();
        let target = {
            let mut inner = self.search.inner.borrow_mut();
            let total = inner.matches.len();
            if total == 0 {
                return SearchStatus::default();
            }
            let next = match (inner.current, forward) {
                (None, _) => 0,
                (Some(index), true) => (index + 1) % total,
                (Some(index), false) => (index + total - 1) % total,
            };
            inner.current = Some(next);
            inner.matches[next].start().line
        };
        self.reveal(target);
        self.search_status()
    }

    /// Ends the search and takes the highlight off. Reports whether
    /// anything was showing.
    pub fn search_close(&mut self) -> bool {
        let mut inner = self.search.inner.borrow_mut();
        let was_open = !inner.query.is_empty();
        *inner = Inner::default();
        was_open
    }

    pub fn search_status(&self) -> SearchStatus {
        self.search_refresh();
        let inner = self.search.inner.borrow();
        SearchStatus {
            current: inner.current.map_or(0, |index| index + 1),
            total: inner.matches.len(),
        }
    }

    /// The matches that touch the given lines, each flagged when it is the
    /// current one. `screen_cached` asks once per draw, not once per cell.
    pub(super) fn search_visible(&self, top: Line, bottom: Line) -> Vec<(Match, bool)> {
        self.search_refresh();
        let inner = self.search.inner.borrow();
        inner
            .matches
            .iter()
            .enumerate()
            .filter(|(_, found)| found.end().line >= top && found.start().line <= bottom)
            .map(|(index, found)| (found.clone(), inner.current == Some(index)))
            .collect()
    }

    fn search_refresh(&self) {
        let mut inner = self.search.inner.borrow_mut();
        if !inner.stale {
            return;
        }
        inner.stale = false;

        // Followed by position: lines pushed into the history move the
        // content up, and the current match with it.
        let history = self.term.grid().history_size();
        let anchor = inner
            .current
            .and_then(|index| inner.matches.get(index))
            .map(|found| {
                let shift = history as i32 - inner.history as i32;
                Point::new(Line(found.start().line.0 - shift), found.start().column)
            });
        inner.history = history;
        inner.matches.clear();
        inner.current = None;

        let Ok(mut regex) = RegexSearch::new(&escape(&inner.query)) else {
            return;
        };
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        inner.matches = RegexIter::new(start, end, Direction::Right, &self.term, &mut regex)
            .take(MAX_MATCHES)
            .collect();

        if let Some(anchor) = anchor {
            inner.current = inner
                .matches
                .iter()
                .position(|found| *found.start() == anchor);
        }
    }

    /// Scrolls the history just enough to bring a line on screen, and puts
    /// it in the middle when it has to move.
    fn reveal(&mut self, line: Line) {
        let grid = self.term.grid();
        let screen = grid.screen_lines() as i32;
        let offset = grid.display_offset() as i32;
        if line.0 >= -offset && line.0 < screen - offset {
            return;
        }
        let target = (screen / 2 - line.0).clamp(0, grid.history_size() as i32);
        self.term.scroll_display(Scroll::Delta(target - offset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::terminal_render::Marks;

    fn filled() -> Emulator {
        let mut term = Emulator::new(20, 3);
        term.feed(b"alpha\r\nbeta\r\nAlpha two\r\ngamma alpha\r\ndelta");
        term
    }

    #[test]
    fn a_lowercase_query_ignores_case_and_counts_every_match() {
        let mut term = filled();
        assert_eq!(term.search_set("alpha").total, 3);
    }

    #[test]
    fn a_query_with_a_capital_is_case_sensitive() {
        let mut term = filled();
        assert_eq!(term.search_set("Alpha").total, 1);
    }

    #[test]
    fn the_query_is_literal_and_not_a_pattern() {
        let mut term = Emulator::new(20, 3);
        term.feed(b"a.c abc");
        assert_eq!(term.search_set("a.c").total, 1);
    }

    #[test]
    fn stepping_wraps_and_scrolls_the_match_into_view() {
        let mut term = filled();
        term.search_set("alpha");
        let first = term.search_step(true).current;
        let second = term.search_step(true).current;
        assert_eq!(second, first % 3 + 1);
        assert_eq!(term.search_step(false).current, first);
        // The current match is on screen and drawn.
        let screen = term.screen();
        assert!(screen.cells.iter().any(|c| c.marks.has(Marks::SEARCH_HIT)));
    }

    #[test]
    fn closing_removes_the_highlight() {
        let mut term = filled();
        term.search_set("delta");
        assert!(term.search_close());
        let screen = term.screen();
        assert!(screen.cells.iter().all(|c| !c.marks.has(Marks::SEARCH_HIT)));
        assert_eq!(term.search_status(), SearchStatus::default());
    }

    #[test]
    fn new_output_is_searched_too() {
        let mut term = filled();
        assert_eq!(term.search_set("zed").total, 0);
        term.feed(b"\r\nzed");
        assert_eq!(term.search_status().total, 1);
    }
}
