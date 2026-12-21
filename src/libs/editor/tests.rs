use std::time::Instant;

use cosmic_text::{Action, Cursor, Edit, Motion, Selection};

use super::history::GROUP_WINDOW;
use super::*;

fn open(text: &str) -> TextEditor {
    let mut editor = TextEditor::open("/tmp/a.txt", text, 14.0);
    editor.resize(400, 300, 1.0);
    editor
}

fn type_text(editor: &mut TextEditor, text: &str, now: Instant) {
    for c in text.chars() {
        editor.run(Command::Edit(Action::Insert(c)), now);
    }
}

fn shift(motion: Motion) -> Command {
    Command::Move {
        motion,
        extend: true,
    }
}

fn go(motion: Motion) -> Command {
    Command::Move {
        motion,
        extend: false,
    }
}

fn palette() -> Palette {
    use cosmic_text::Color;
    Palette {
        background: Color::rgb(10, 20, 30),
        text: Color::rgb(220, 220, 220),
        cursor: Color::rgb(255, 0, 0),
        selection: Color::rgba(0, 0, 255, 70),
        selected_text: Color::rgb(255, 255, 255),
    }
}

// ---- what the file keeps ------------------------------------------------

#[test]
fn the_text_survives_a_round_trip() {
    let editor = open("server {\n  listen 80;\n}");
    assert_eq!(editor.text(), "server {\n  listen 80;\n}");
    assert!(!editor.dirty());
}

#[test]
fn crlf_comes_back_as_crlf_and_is_not_modified() {
    let source = "a\r\nb\r\nc\r\n";
    let editor = open(source);
    assert_eq!(editor.text(), source);
    assert!(!editor.dirty());
}

#[test]
fn a_missing_final_newline_stays_missing() {
    let editor = open("a\r\nb");
    assert_eq!(editor.text(), "a\r\nb");
    assert!(!editor.dirty());
}

/// A line the user adds to a CRLF file is CRLF too.
#[test]
fn a_new_line_follows_the_file() {
    let mut editor = open("a\r\nb");
    editor.run(Command::Edit(Action::Enter), Instant::now());
    assert_eq!(editor.text(), "\r\na\r\nb");
    assert!(editor.dirty());
}

#[test]
fn mixed_endings_are_preserved_line_by_line() {
    let source = "a\r\nb\nc\rd";
    let editor = open(source);
    assert_eq!(editor.text(), source);
    assert!(!editor.dirty());
}

#[test]
fn byte_len_matches_the_text() {
    for source in ["", "a", "a\nb\n", "a\r\nb\r\nc"] {
        assert_eq!(open(source).byte_len(), source.len(), "{source:?}");
    }
}

// ---- saving ---------------------------------------------------------------

#[test]
fn saving_makes_the_current_state_the_clean_one() {
    let mut editor = open("abc");
    let now = Instant::now();
    editor.run(Command::Edit(Action::Insert('x')), now);
    assert!(editor.dirty());
    let (text, state) = editor.snapshot();
    editor.mark_saved(state);
    assert!(!editor.dirty());
    assert_eq!(text, "xabc");
}

/// Typing while a save is in flight must not be marked as saved.
#[test]
fn typing_during_a_save_stays_modified() {
    let mut editor = open("abc");
    let now = Instant::now();
    editor.run(Command::Edit(Action::Insert('x')), now);
    let (_, state) = editor.snapshot();
    editor.run(Command::Edit(Action::Insert('y')), now);
    editor.mark_saved(state);
    assert!(editor.dirty());
}

#[test]
fn undoing_back_to_the_saved_text_is_clean() {
    let mut editor = open("abc");
    let now = Instant::now();
    editor.run(Command::Edit(Action::Insert('x')), now);
    assert!(editor.dirty());
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "abc");
    assert!(!editor.dirty());
    editor.run(Command::Redo, now);
    assert_eq!(editor.text(), "xabc");
    assert!(editor.dirty());
}

// ---- selection by keyboard ------------------------------------------------

#[test]
fn shift_arrows_select_and_plain_arrows_clear() {
    let mut editor = open("hello world");
    let now = Instant::now();
    for _ in 0..5 {
        editor.run(shift(Motion::Right), now);
    }
    assert_eq!(editor.selected_text().as_deref(), Some("hello"));
    editor.run(shift(Motion::Left), now);
    assert_eq!(editor.selected_text().as_deref(), Some("hell"));

    // A plain arrow with a selection collapses it to the edge it points at.
    editor.run(go(Motion::Left), now);
    assert!(editor.selected_text().is_none());
    assert_eq!(editor.cursor(), (1, 1));

    // And a plain arrow that is not horizontal just clears it.
    editor.run(shift(Motion::Right), now);
    assert!(editor.has_selection());
    editor.run(go(Motion::Down), now);
    assert!(!editor.has_selection());
}

#[test]
fn select_all_takes_every_line() {
    let mut editor = open("one\ntwo\nthree");
    editor.run(Command::SelectAll, Instant::now());
    assert_eq!(editor.selected_text().as_deref(), Some("one\ntwo\nthree"));
}

#[test]
fn ctrl_home_and_end_cross_the_whole_file() {
    let mut editor = open("one\ntwo\nthree");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    assert_eq!(editor.cursor(), (3, 6));
    editor.run(shift(Motion::BufferStart), now);
    assert_eq!(editor.selected_text().as_deref(), Some("one\ntwo\nthree"));
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let mut editor = open("hello world");
    let now = Instant::now();
    for _ in 0..5 {
        editor.run(shift(Motion::Right), now);
    }
    editor.run(Command::Edit(Action::Insert('X')), now);
    assert_eq!(editor.text(), "X world");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "hello world");
}

#[test]
fn home_and_end_stop_at_the_edge_of_the_visual_line() {
    let long = "a".repeat(300);
    let mut editor = open(&long);
    editor.resize(120, 300, 1.0);
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    editor.run(go(Motion::Home), now);
    let (_, column) = editor.cursor();
    assert!(
        column > 1,
        "Home went all the way to the start of a wrapped line"
    );
    assert!(column < 300);
    editor.run(go(Motion::End), now);
    assert!(editor.cursor().1 > column);
}

#[test]
fn ctrl_backspace_deletes_a_word() {
    let mut editor = open("one two three");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    editor.run(Command::DeleteWord { forward: false }, now);
    assert_eq!(editor.text(), "one two ");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "one two three");

    editor.run(go(Motion::BufferStart), now);
    editor.run(Command::DeleteWord { forward: true }, now);
    assert_eq!(editor.text(), " two three");
    // At the very start there is nothing before: nothing happens and nothing is recorded.
    editor.run(go(Motion::BufferStart), now);
    editor.run(Command::DeleteWord { forward: false }, now);
    assert_eq!(editor.text(), " two three");
}

// ---- undo -----------------------------------------------------------------

#[test]
fn undo_goes_back_a_word_at_a_time() {
    let mut editor = open("");
    let now = Instant::now();
    type_text(&mut editor, "hello world", now);
    assert_eq!(editor.text(), "hello world");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "hello ");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "");
    assert!(!editor.dirty());
    editor.run(Command::Redo, now);
    editor.run(Command::Redo, now);
    assert_eq!(editor.text(), "hello world");
}

#[test]
fn a_pause_or_a_move_splits_the_group() {
    let mut editor = open("");
    let now = Instant::now();
    type_text(&mut editor, "ab", now);
    type_text(&mut editor, "cd", now + GROUP_WINDOW * 2);
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "ab");

    let mut editor = open("");
    type_text(&mut editor, "ab", now);
    editor.run(go(Motion::Left), now);
    editor.run(go(Motion::Right), now);
    type_text(&mut editor, "cd", now);
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "ab");
}

#[test]
fn backspacing_in_a_row_is_one_entry() {
    let mut editor = open("abcdef");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    for _ in 0..3 {
        editor.run(Command::Edit(Action::Backspace), now);
    }
    assert_eq!(editor.text(), "abc");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "abcdef");
}

#[test]
fn undo_with_nothing_to_undo_changes_nothing() {
    let mut editor = open("abc");
    editor.run(Command::Undo, Instant::now());
    editor.run(Command::Redo, Instant::now());
    assert_eq!(editor.text(), "abc");
    assert!(!editor.dirty());
}

// ---- a stale selection must never panic -------------------------------------

/// The scenario that killed every SSH session once: a selection made over text
/// that an undo then shortens.
#[test]
fn a_selection_does_not_survive_an_undo_that_shortens_the_text() {
    let mut editor = open("ab");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    editor.paste("\nlonger line here", 1 << 20, now).unwrap();
    editor.run(Command::SelectAll, now);
    assert_eq!(editor.selected_text().unwrap(), "ab\nlonger line here");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "ab");
    assert!(editor.selected_text().is_none());
    assert!(!editor.has_selection());
    // And the same for redo.
    editor.run(Command::SelectAll, now);
    editor.run(Command::Redo, now);
    assert!(editor.selected_text().is_none());
}

/// Even a selection planted from outside, past the end of the text, in the middle
/// of a character, is pulled back before anything indexes with it.
#[test]
fn a_selection_outside_the_text_is_clamped_before_every_use() {
    let planted = |editor: &mut TextEditor| {
        editor.ed.set_cursor(Cursor::new(0, 1));
        editor
            .ed
            .set_selection(Selection::Normal(Cursor::new(50, 900)));
    };
    let now = Instant::now();
    // "é" is two bytes: index 1 is inside it.
    let source = "é€x\nsecond";

    let mut editor = open(source);
    planted(&mut editor);
    assert!(editor.selected_text().is_some());

    for command in [
        Command::Edit(Action::Insert('z')),
        Command::Edit(Action::Backspace),
        Command::Edit(Action::Delete),
        Command::Edit(Action::Indent),
        Command::Edit(Action::Unindent),
        Command::DeleteWord { forward: false },
        go(Motion::Left),
        shift(Motion::Up),
        Command::Undo,
        Command::Redo,
        Command::ClearSelection,
    ] {
        let mut editor = open(source);
        planted(&mut editor);
        editor.run(command, now);
        let _ = editor.text();
    }

    let mut editor = open(source);
    editor
        .ed
        .set_selection(Selection::Normal(Cursor::new(0, 1)));
    editor.ed.set_cursor(Cursor::new(0, 4));
    let copied = editor.selected_text().unwrap_or_default();
    assert!(copied.is_char_boundary(0));

    let mut editor = open(source);
    planted(&mut editor);
    let mut pixels = vec![0u8; 400 * 300 * 4];
    editor.render_into(palette(), &mut pixels);
    assert!(editor.paste("x", 1 << 20, now).is_ok());

    for stale in [
        Selection::Line(Cursor::new(77, 3)),
        Selection::Word(Cursor::new(0, 9999)),
    ] {
        let mut editor = open(source);
        editor.ed.set_selection(stale);
        let _ = editor.selected_text();
        editor.run(Command::Edit(Action::Insert('q')), now);
    }
}

#[test]
fn an_empty_selection_does_not_swallow_backspace() {
    let mut editor = open("abc");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    let here = editor.ed.cursor();
    editor.ed.set_selection(Selection::Normal(here));
    editor.run(Command::Edit(Action::Backspace), now);
    assert_eq!(editor.text(), "ab");
}

mod more;

/// Latin, U+2029, Hebrew: cosmic-text keeps it as one line, the bidi pass sees
/// two paragraphs of different direction, and `ShapeLine::build` asserted.
#[test]
fn a_paragraph_separator_between_scripts_does_not_abort_shaping() {
    for hostile in [
        "abc\u{2029}\u{5d0}\u{5d1}\n",
        "abc\u{85}\u{5d0}",
        "abc\u{1c}\u{5d0}",
        "abc\u{2028}\u{5d0}",
    ] {
        let mut editor = open(hostile);
        let mut pixels = vec![0u8; 400 * 300 * 4];
        editor.render_into(palette(), &mut pixels);
        assert!(!editor.text().contains('\u{2029}'));
        assert!(!editor.text().contains('\u{85}'));
    }
    assert_eq!(open("a\u{2029}\u{5d0}").replaced(), 1);
}

#[test]
fn pasting_a_paragraph_separator_between_scripts_is_safe() {
    let mut editor = open("abc");
    editor
        .paste("x\u{2029}\u{5d0}\u{5d1}", 1 << 20, Instant::now())
        .unwrap();
    let mut pixels = vec![0u8; 400 * 300 * 4];
    editor.render_into(palette(), &mut pixels);
    assert_eq!(editor.text(), "x\n\u{5d0}\u{5d1}abc");
}

/// The caret sits two columns into four spaces: cosmic-text subtracted the
/// width of the removed indent from an index smaller than it.
#[test]
fn shift_tab_inside_the_indentation_does_not_underflow() {
    let mut editor = open("    x\n");
    editor.run(go(Motion::Home), Instant::now());
    editor.run(go(Motion::Right), Instant::now());
    editor.run(go(Motion::Right), Instant::now());
    editor.run(Command::Edit(Action::Unindent), Instant::now());
    assert_eq!(editor.text(), "x\n");
}

// ---- Tab writes what the file uses --------------------------------------

#[test]
fn tab_in_a_makefile_writes_a_tab() {
    let now = Instant::now();
    let mut editor = TextEditor::open("/srv/Makefile", "all:\n", 14.0);
    editor.resize(400, 300, 1.0);
    editor.run(go(Motion::BufferEnd), now);
    editor.run(Command::Edit(Action::Indent), now);
    type_text(&mut editor, "echo hi", now);
    assert_eq!(editor.text(), "all:\n\techo hi");
}

#[test]
fn tab_in_a_yaml_file_writes_its_own_width() {
    let now = Instant::now();
    let mut editor = TextEditor::open("/srv/a.yaml", "a:\n  b: 1\n", 14.0);
    editor.resize(400, 300, 1.0);
    editor.run(go(Motion::BufferEnd), now);
    editor.run(Command::Edit(Action::Indent), now);
    assert_eq!(editor.text(), "a:\n  b: 1\n  ");
}

#[test]
fn enter_keeps_the_indentation_of_the_line_it_leaves() {
    let now = Instant::now();
    let mut editor = TextEditor::open("/srv/a.yaml", "a:\n  b: 1", 14.0);
    editor.resize(400, 300, 1.0);
    editor.run(go(Motion::BufferEnd), now);
    editor.run(Command::Edit(Action::Enter), now);
    type_text(&mut editor, "c: 2", now);
    assert_eq!(editor.text(), "a:\n  b: 1\n  c: 2");
}
