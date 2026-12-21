//! Every way to change the text or move the cursor.
//!
//! **A selection can never be stale here.** cosmic-text indexes a line and a
//! byte offset in `copy_selection`, `selection_bounds` and `delete_range`
//! without checking them, so a selection (or cursor) that outlives the text it
//! pointed into — after an undo, a paste, a reload — would panic the interface
//! thread, and with it every open SSH session. Nothing in this module reaches
//! `self.ed` except through [`TextEditor::live`], which first pulls the cursor
//! and every selection anchor back into the buffer.
//! Undo and redo also clear the selection before they apply anything.

use std::time::Instant;

use cosmic_text::{Action, Buffer, Cursor, Edit, LayoutCursor, Motion, Selection};

use super::history::Kind;
use super::indent::Indent;
use super::keys::Command;
use super::paste::{self, Refused};
use super::TextEditor;

/// The nearest valid position to `cursor`: an existing line, an index inside it,
/// on a character boundary.
fn clamp(buffer: &Buffer, cursor: Cursor) -> Cursor {
    let Some(last) = buffer.lines.len().checked_sub(1) else {
        return Cursor::default();
    };
    let (line, mut index) = if cursor.line > last {
        (last, usize::MAX)
    } else {
        (cursor.line, cursor.index)
    };
    let text = buffer.lines[line].text();
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    Cursor::new_with_affinity(line, index, cursor.affinity)
}

fn sanitize(ed: &mut cosmic_text::Editor<'static>) {
    let cursor = ed.cursor();
    let fixed = ed.with_buffer(|buffer| clamp(buffer, cursor));
    ed.set_cursor(fixed);

    let selection = match ed.selection() {
        Selection::None => Selection::None,
        // Kept even when it is empty: that is how a selection starts, before the
        // cursor moves away from its anchor. `drop_empty` removes it where it matters.
        Selection::Normal(anchor) => Selection::Normal(ed.with_buffer(|b| clamp(b, anchor))),
        Selection::Line(anchor) => Selection::Line(ed.with_buffer(|b| clamp(b, anchor))),
        Selection::Word(anchor) => Selection::Word(ed.with_buffer(|b| clamp(b, anchor))),
    };
    ed.set_selection(selection);
}

/// Moves a caret or anchor that sits inside a line's leading whitespace to its end.
///
/// cosmic-text's Unindent computes `index -= after_whitespace - last_indent`
/// for a caret inside the indentation, which underflows when the caret is
/// nearer the line start than the width removed (debug panics, release wraps).
/// From the end of the whitespace the subtraction is always in range.
fn leave_indentation(ed: &mut cosmic_text::Editor<'static>) {
    let cursor = ed.cursor();
    let moved = ed.with_buffer(|b| after_indent(b, cursor));
    ed.set_cursor(moved);
    let selection = match ed.selection() {
        Selection::None => Selection::None,
        Selection::Normal(a) => Selection::Normal(ed.with_buffer(|b| after_indent(b, a))),
        Selection::Line(a) => Selection::Line(ed.with_buffer(|b| after_indent(b, a))),
        Selection::Word(a) => Selection::Word(ed.with_buffer(|b| after_indent(b, a))),
    };
    ed.set_selection(selection);
}

fn after_indent(buffer: &Buffer, at: Cursor) -> Cursor {
    let Some(line) = buffer.lines.get(at.line) else {
        return at;
    };
    let text = line.text();
    let end = text
        .char_indices()
        .find(|(_, c)| !c.is_whitespace())
        .map_or(text.len(), |(index, _)| index);
    if at.index < end {
        Cursor::new_with_affinity(at.line, end, at.affinity)
    } else {
        at
    }
}

/// What kind of edit an action is, and whether it ends the group of keystrokes.
fn classify(action: Action, had_selection: bool) -> (Kind, bool) {
    if had_selection {
        return (Kind::Other, true);
    }
    match action {
        Action::Insert(c) => (Kind::Typed, c.is_whitespace()),
        Action::Backspace => (Kind::Backspaced, false),
        Action::Delete => (Kind::Deleted, false),
        _ => (Kind::Other, true),
    }
}

impl TextEditor {
    /// The editor, with its cursor and selection guaranteed to be inside the text.
    pub(super) fn live(&mut self) -> &mut cosmic_text::Editor<'static> {
        sanitize(&mut self.ed);
        &mut self.ed
    }

    /// Runs a raw action and keeps the cursor on screen.
    pub(super) fn act(&mut self, action: Action) {
        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let ed = self.live();
        ed.action(&mut shared.fonts, action);
        Edit::shape_as_needed(ed, &mut shared.fonts, false);
    }

    /// Is there text selected?
    pub fn has_selection(&mut self) -> bool {
        self.live()
            .selection_bounds()
            .is_some_and(|(start, end)| start != end)
    }

    /// The selected text, for the clipboard. `None` when nothing is selected.
    pub fn selected_text(&mut self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        self.live().copy_selection().filter(|text| !text.is_empty())
    }

    /// Applies a command. Copy, Cut, Paste and Save need the clipboard or the
    /// server, which are the caller's: here they do nothing.
    pub fn run(&mut self, command: Command, now: Instant) {
        match command {
            Command::Edit(action) => self.edit(action, now),
            Command::Move { motion, extend } => self.move_cursor(motion, extend),
            Command::DeleteWord { forward } => self.delete_word(forward, now),
            Command::SelectAll => self.select_all(),
            Command::Undo => {
                self.step(true);
            }
            Command::Redo => {
                self.step(false);
            }
            Command::ClearSelection => {
                self.history.break_group();
                self.live().set_selection(Selection::None);
            }
            Command::Copy | Command::Cut | Command::Paste | Command::Save => {}
        }
    }

    /// Deletes the selection, as Cut does after the clipboard took the text.
    pub fn delete_selection(&mut self, now: Instant) {
        if self.has_selection() {
            self.edit(Action::Backspace, now);
        }
    }

    /// One recorded edit.
    fn edit(&mut self, action: Action, now: Instant) {
        self.drop_empty_selection();
        let had_selection = self.has_selection();
        // In a file indented with tabs the Tab key writes one. The library only
        // knows spaces; a selection is still indented by it, with spaces.
        let action = if action == Action::Indent && !had_selection && self.indent == Indent::Tabs {
            Action::Insert('\t')
        } else {
            action
        };
        let before = self.ed.cursor();
        let state = self.history.current();
        let (kind, closes) = classify(action, had_selection);

        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let ed = self.live();
        if action == Action::Unindent {
            leave_indentation(ed);
        }
        ed.start_change();
        ed.action(&mut shared.fonts, action);
        let change = ed.finish_change();
        Edit::shape_as_needed(ed, &mut shared.fonts, false);
        let after = ed.cursor();

        if let Some(change) = change {
            self.history
                .record(change, kind, before, after, closes, now);
        }
        if self.history.current() != state {
            self.needs_restyle = true;
        }
    }

    /// Moves the cursor, growing the selection when `extend`.
    fn move_cursor(&mut self, motion: Motion, extend: bool) {
        self.history.break_group();
        let motion = self.visual_line(motion);
        let ed = self.live();
        let cursor = ed.cursor();

        if extend {
            let anchor = match ed.selection() {
                Selection::Normal(_) => None,
                Selection::None => Some(cursor),
                // Growing a word or line selection by keys continues from its far end.
                Selection::Word(_) | Selection::Line(_) => Some(
                    ed.selection_bounds()
                        .map(|(start, end)| if cursor == end { start } else { end })
                        .unwrap_or(cursor),
                ),
            };
            if let Some(anchor) = anchor {
                ed.set_selection(Selection::Normal(anchor));
            }
        } else if let Some((start, end)) = ed.selection_bounds().filter(|(a, b)| a != b) {
            ed.set_selection(Selection::None);
            // Left and Right with a selection collapse it to the edge they point at.
            let edge = match motion {
                Motion::Left | Motion::Previous => Some(start),
                Motion::Right | Motion::Next => Some(end),
                _ => None,
            };
            if let Some(edge) = edge {
                ed.set_cursor(edge);
                self.follow();
                return;
            }
        }
        self.act(Action::Motion(motion));
    }

    /// Home and End go to the edge of the visual line, not of the file's line:
    /// on a wrapped line the library's own Home would jump to the line's very start.
    fn visual_line(&mut self, motion: Motion) -> Motion {
        if !matches!(motion, Motion::Home | Motion::End) {
            return motion;
        }
        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let cursor = self.live().cursor();
        let target = self.ed.with_buffer_mut(|buffer| {
            let at = buffer.layout_cursor(&mut shared.fonts, cursor)?;
            let glyphs = buffer
                .line_layout(&mut shared.fonts, cursor.line)?
                .get(at.layout)?
                .glyphs
                .len();
            let glyph = if motion == Motion::Home { 0 } else { glyphs };
            Some(LayoutCursor::new(cursor.line, at.layout, glyph))
        });
        target.map_or(motion, Motion::LayoutCursor)
    }

    fn follow(&mut self) {
        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        Edit::shape_as_needed(self.live(), &mut shared.fonts, false);
    }

    fn select_all(&mut self) {
        self.history.break_group();
        let ed = self.live();
        let end = ed.with_buffer(|buffer| {
            let last = buffer.lines.len().saturating_sub(1);
            let len = buffer.lines.get(last).map_or(0, |line| line.text().len());
            Cursor::new(last, len)
        });
        ed.set_selection(Selection::Normal(Cursor::new(0, 0)));
        ed.set_cursor(end);
        self.follow();
    }

    /// Ctrl+Backspace and Ctrl+Delete: one word, or the selection if there is one.
    fn delete_word(&mut self, forward: bool, now: Instant) {
        if !self.has_selection() {
            let cursor = self.live().cursor();
            self.live().set_selection(Selection::Normal(cursor));
            let motion = if forward {
                Motion::NextWord
            } else {
                Motion::PreviousWord
            };
            self.act(Action::Motion(motion));
            if self.ed.cursor() == cursor {
                self.live().set_selection(Selection::None);
                return;
            }
        }
        self.edit(Action::Backspace, now);
    }

    /// Undoes or redoes one entry. Returns whether there was one.
    fn step(&mut self, undo: bool) -> bool {
        let change = if undo {
            self.history.take_undo()
        } else {
            self.history.take_redo()
        };
        let Some(change) = change else {
            return false;
        };
        // The selection pointed into the text as it was; apply_change does not
        // move it, so it goes first.
        let ed = self.live();
        ed.set_selection(Selection::None);
        let _ = ed.finish_change();
        let applied = ed.apply_change(&change);
        debug_assert!(applied, "no change is pending when undoing");

        self.history.break_group();
        self.needs_restyle = true;
        self.reveal_cursor();
        true
    }

    /// Inserts clipboard text as ONE undo entry. Refused when the file would pass
    /// `max_bytes`.
    pub fn paste(&mut self, raw: &str, max_bytes: usize, now: Instant) -> Result<(), Refused> {
        let text = paste::clean(raw);
        if text.is_empty() {
            return Ok(());
        }
        let selected = self.selected_text().map_or(0, |text| text.len());
        if self.byte_len() - selected + text.len() > max_bytes {
            return Err(Refused::TooLarge);
        }

        let before = self.ed.cursor();
        let state = self.history.current();
        let ed = self.live();
        ed.start_change();
        ed.insert_string(&text, None);
        let change = ed.finish_change();
        let after = ed.cursor();
        if let Some(change) = change {
            self.history
                .record(change, Kind::Other, before, after, true, now);
        }
        if self.history.current() != state {
            self.needs_restyle = true;
        }
        self.follow();
        Ok(())
    }
}

impl TextEditor {
    /// Scrolls so the cursor is on screen. `apply_change` moves the cursor without
    /// flagging it, so undo and redo ask for this explicitly.
    fn reveal_cursor(&mut self) {
        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let cursor = self.live().cursor();
        self.ed
            .with_buffer_mut(|buffer| buffer.shape_until_cursor(&mut shared.fonts, cursor, false));
    }
}

impl TextEditor {
    /// An empty selection is no selection. Left in place before an edit it would
    /// make Backspace "delete" nothing, because the library believes it already
    /// deleted the (empty) selection.
    fn drop_empty_selection(&mut self) {
        if !self.has_selection() {
            self.live().set_selection(Selection::None);
        }
    }
}
