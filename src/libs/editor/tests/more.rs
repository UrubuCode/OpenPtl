use std::time::{Duration, Instant};

use cosmic_text::Motion;

use super::*;

// ---- paste ------------------------------------------------------------------

#[test]
fn a_paste_is_one_undo_and_is_cleaned() {
    let mut editor = open("ab");
    let now = Instant::now();
    editor.run(go(Motion::BufferEnd), now);
    editor.paste("x\r\ny\u{1b}[0m\tz\r", 1 << 20, now).unwrap();
    assert_eq!(editor.text(), "abx\ny[0m\tz\n");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "ab");
}

#[test]
fn a_paste_replaces_the_selection_in_one_step() {
    let mut editor = open("hello world");
    let now = Instant::now();
    editor.run(Command::SelectAll, now);
    editor.paste("bye", 1 << 20, now).unwrap();
    assert_eq!(editor.text(), "bye");
    editor.run(Command::Undo, now);
    assert_eq!(editor.text(), "hello world");
}

#[test]
fn a_paste_into_a_crlf_file_comes_out_crlf() {
    let mut editor = open("a\r\nb\r\n");
    editor.paste("x\ny", 1 << 20, Instant::now()).unwrap();
    assert_eq!(editor.text(), "x\r\nya\r\nb\r\n");
}

#[test]
fn a_paste_past_the_limit_is_refused_and_changes_nothing() {
    let mut editor = open("abc");
    let result = editor.paste(&"x".repeat(100), 50, Instant::now());
    assert_eq!(result, Err(Refused::TooLarge));
    assert_eq!(editor.text(), "abc");
    assert!(!editor.dirty());
}

#[test]
fn a_paste_that_replaces_counts_what_it_removes() {
    let mut editor = open(&"a".repeat(40));
    editor.run(Command::SelectAll, Instant::now());
    // 40 removed, 45 added, limit 50: fits.
    assert!(editor.paste(&"b".repeat(45), 50, Instant::now()).is_ok());
}

// ---- the pointer --------------------------------------------------------------

#[test]
fn dragging_selects_and_releasing_keeps_it() {
    let mut editor = open("hello world");
    let now = Instant::now();
    editor.press(2.0, 5.0, false, now);
    editor.drag(380.0, 5.0);
    editor.release();
    assert_eq!(editor.selected_text().as_deref(), Some("hello world"));
    // A move after the release is not a drag.
    editor.drag(2.0, 5.0);
    assert_eq!(editor.selected_text().as_deref(), Some("hello world"));
}

#[test]
fn a_plain_click_clears_the_selection() {
    let mut editor = open("hello world");
    let now = Instant::now();
    editor.run(Command::SelectAll, now);
    editor.press(2.0, 5.0, false, now + Duration::from_secs(5));
    editor.release();
    assert!(editor.selected_text().is_none());
}

#[test]
fn double_click_takes_a_word_and_triple_click_a_line() {
    let mut editor = open("hello world\nsecond");
    let now = Instant::now();
    // Inside "hello".
    editor.press(10.0, 5.0, false, now);
    editor.release();
    editor.press(10.0, 5.0, false, now + Duration::from_millis(100));
    editor.release();
    assert_eq!(editor.selected_text().as_deref(), Some("hello"));
    editor.press(10.0, 5.0, false, now + Duration::from_millis(200));
    editor.release();
    assert_eq!(editor.selected_text().as_deref(), Some("hello world"));
}

#[test]
fn shift_click_extends_from_the_cursor() {
    let mut editor = open("hello world");
    let now = Instant::now();
    editor.press(2.0, 5.0, false, now);
    editor.release();
    editor.press(380.0, 5.0, true, now + Duration::from_secs(5));
    editor.release();
    assert_eq!(editor.selected_text().as_deref(), Some("hello world"));
}

#[test]
fn clicks_in_a_row_are_counted_and_cycle() {
    let mut tracker = pointer::ClickTracker::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    assert_eq!(tracker.register(at(0), 10.0, 10.0, 1.0), 1);
    assert_eq!(tracker.register(at(100), 11.0, 10.0, 1.0), 2);
    assert_eq!(tracker.register(at(200), 11.0, 10.0, 1.0), 3);
    assert_eq!(tracker.register(at(300), 11.0, 10.0, 1.0), 1);
    // Too late, or too far, is a fresh click.
    assert_eq!(tracker.register(at(1000), 11.0, 10.0, 1.0), 1);
    assert_eq!(tracker.register(at(1100), 200.0, 10.0, 1.0), 1);
}

// ---- drawing ------------------------------------------------------------------

#[test]
fn rendering_fills_the_buffer_in_place() {
    let mut editor = open("hello\nworld");
    let mut pixels = vec![0u8; 400 * 300 * 4];
    editor.run(Command::SelectAll, Instant::now());
    editor.render_into(palette(), &mut pixels);
    // The corner is untouched background, fully opaque.
    let last = pixels.len() - 4;
    assert_eq!(&pixels[last..], &[10, 20, 30, 255]);
    // Something was drawn on top of it.
    assert!(pixels.chunks(4).any(|p| p != [10, 20, 30, 255]));
}

#[test]
fn a_buffer_that_is_too_small_is_left_alone() {
    let mut editor = open("hello");
    let mut pixels = vec![7u8; 16];
    editor.render_into(palette(), &mut pixels);
    assert!(pixels.iter().all(|&b| b == 7));
}

#[test]
fn a_cursor_move_alone_does_not_redo_the_highlighting() {
    let mut editor = open("let x = 1;");
    let mut pixels = vec![0u8; 400 * 300 * 4];
    editor.render_into(palette(), &mut pixels);
    assert!(!editor.needs_restyle);
    editor.run(go(Motion::Right), Instant::now());
    assert!(!editor.needs_restyle);
    editor.run(Command::Edit(Action::Insert('y')), Instant::now());
    assert!(editor.needs_restyle);
}

#[test]
fn a_new_scale_makes_the_font_larger() {
    let mut editor = open("hello");
    let before = editor.ed.with_buffer(|b| b.metrics().font_size);
    editor.resize(800, 600, 2.0);
    let after = editor.ed.with_buffer(|b| b.metrics().font_size);
    assert!((after - before * 2.0).abs() < 0.01);
}
