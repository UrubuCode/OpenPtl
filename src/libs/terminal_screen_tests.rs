use super::*;

fn cell(term: &Emulator, row: usize, col: usize) -> Cell {
    *term.screen().cell(row, col)
}

/// The defect being fixed: every attribute must survive the trip.
#[test]
fn every_attribute_reaches_the_screen() {
    let mut term = Emulator::new(20, 3);
    term.feed(b"\x1b[1mB\x1b[0m\x1b[2mD\x1b[0m\x1b[3mI\x1b[0m\x1b[7mV\x1b[0m\x1b[8mH\x1b[0m\x1b[9mS\x1b[0m");
    let want = [
        Attrs::BOLD,
        Attrs::DIM,
        Attrs::ITALIC,
        Attrs::INVERSE,
        Attrs::HIDDEN,
        Attrs::STRIKE,
    ];
    for (col, bit) in want.into_iter().enumerate() {
        assert_eq!(cell(&term, 0, col).attrs, bit, "column {col}");
    }
}

#[test]
fn every_underline_kind_and_its_colour_survive() {
    let mut term = Emulator::new(20, 3);
    term.feed(b"\x1b[4ma\x1b[4:2mb\x1b[4:3mc\x1b[4:4md\x1b[4:5me\x1b[0m");
    term.feed(b"\x1b[4m\x1b[58;2;1;2;3mf\x1b[0m");
    let kinds = [
        Underline::Single,
        Underline::Double,
        Underline::Curly,
        Underline::Dotted,
        Underline::Dashed,
    ];
    for (col, kind) in kinds.into_iter().enumerate() {
        assert_eq!(cell(&term, 0, col).underline, kind, "column {col}");
    }
    assert_eq!(
        cell(&term, 0, 5).underline_color,
        Some(Color::Rgb(Rgb(1, 2, 3)))
    );
}

#[test]
fn table_colours_stay_indices_and_true_colour_is_rgb() {
    let mut term = Emulator::new(20, 3);
    term.feed(b"\x1b[31ma\x1b[38;5;200mb\x1b[48;2;9;8;7mc\x1b[0md");
    assert_eq!(cell(&term, 0, 0).fg, Color::Indexed(1));
    assert_eq!(cell(&term, 0, 1).fg, Color::Indexed(200));
    assert_eq!(cell(&term, 0, 2).bg, Color::Rgb(Rgb(9, 8, 7)));
    assert_eq!(cell(&term, 0, 3).fg, Color::Default);
    assert_eq!(cell(&term, 0, 3).bg, Color::Default);
}

#[test]
fn a_hidden_cursor_produces_no_cursor() {
    let mut term = Emulator::new(20, 3);
    assert!(term.screen().cursor.is_some());
    term.feed(b"\x1b[?25l");
    assert!(term.screen().cursor.is_none());
    term.feed(b"\x1b[?25h");
    assert!(term.screen().cursor.is_some());
}

#[test]
fn the_cursor_has_its_position_and_shape() {
    let mut term = Emulator::new(20, 3);
    term.feed(b"ab\r\nc\x1b[6 q");
    let cursor = term.screen().cursor.unwrap();
    assert_eq!((cursor.row, cursor.col), (1, 1));
    assert_eq!(cursor.shape, CursorShape::Bar);
    assert!(!term.screen_focused(false).cursor.unwrap().focused);
}

#[test]
fn a_wide_character_is_two_and_its_spacer_is_zero() {
    let mut term = Emulator::new(20, 3);
    term.feed("漢a".as_bytes());
    assert_eq!(cell(&term, 0, 0).width, 2);
    assert_eq!(cell(&term, 0, 1).width, 0);
    assert_eq!(cell(&term, 0, 2).width, 1);
    assert_eq!(cell(&term, 0, 2).ch, 'a');
}

#[test]
fn search_hits_and_the_current_one_are_marked() {
    let mut term = Emulator::new(20, 3);
    term.feed(b"foo bar foo");
    term.search_set("foo");
    let screen = term.screen();
    assert!(screen.cell(0, 0).marks.has(Marks::SEARCH_HIT));
    assert!(screen.cell(0, 8).marks.has(Marks::SEARCH_HIT));
    assert!(!screen.cell(0, 4).marks.has(Marks::SEARCH_HIT));
    let current = (0..20).filter(|c| screen.cell(0, *c).marks.has(Marks::SEARCH_CURRENT));
    assert_eq!(current.count(), 3, "exactly one hit is the current one");
}

/// The damage path must produce what a full read produces.
#[test]
fn the_cached_screen_equals_a_full_read() {
    let mut term = Emulator::new(30, 5);
    term.feed(b"one\r\ntwo\x1b[31m red\x1b[0m\r\nthree");
    let cached = term.screen_cached(true).cells.clone();
    assert_eq!(cached, term.screen().cells);
    term.feed(b"\x1b[2;1Hxx\x1b[1m!\x1b[0m");
    let cached = term.screen_cached(true).cells.clone();
    assert_eq!(cached, term.screen().cells);
    term.search_set("xx");
    let cached = term.screen_cached(true).cells.clone();
    assert_eq!(cached, term.screen().cells);
    term.feed(b"\x1b[3;3Hxx");
    let cached = term.screen_cached(true).clone();
    let full = term.screen();
    assert_eq!(cached.cells, full.cells);
    assert_eq!(cached.cursor, full.cursor);
}

/// alacritty's MIN_COLUMNS is 2: a one-column grid is never built, at birth or
/// by a resize, and text still flows through it.
#[test]
fn a_grid_is_never_narrower_than_alacritty_allows() {
    let mut term = Emulator::new(1, 1);
    term.feed(b"abc\r\ndef");
    term.resize(0, 0);
    term.feed(b"ghi");
    assert!(term.screen().cols >= 2);
}
