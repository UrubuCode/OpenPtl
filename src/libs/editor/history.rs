//! Undo and redo, on top of cosmic-text's change tracking.
//!
//! The library records every insertion and removal between `start_change` and
//! `finish_change`; the stack is ours.
//!
//! **Granularity.** One entry per word, not per letter. Typing in a row merges
//! into the entry on top until something closes it: a space or any other
//! whitespace (which still belongs to the word it ends), a line break, a
//! movement or click (`break_group`), another kind of edit, a gap of more than
//! [`GROUP_WINDOW`] between keystrokes, or a save. Pasting, replacing a
//! selection, indenting a block and Enter are one entry each.
//!
//! **Cap.** The stack holds at most [`HISTORY_CAP_BYTES`] of text, counting
//! every inserted or removed piece plus a fixed cost per piece; the oldest
//! entries are dropped first. Replacing a whole 2 MiB file stores it twice, so
//! the cap leaves room for a few of those, and a single entry is never dropped
//! for being large: the last thing the user did can always be undone.
//!
//! **Modified.** Every state of the text has a number. Saving remembers the
//! number it wrote, undoing back to it makes the file clean again, and no copy
//! of the original is kept.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use cosmic_text::{Change, Cursor};

/// Keystrokes further apart than this start a new entry.
pub const GROUP_WINDOW: Duration = Duration::from_millis(500);

/// The most text, in bytes, the undo stack keeps for one file.
pub const HISTORY_CAP_BYTES: usize = 8 * 1024 * 1024;

/// What each piece of a change costs besides its text: the cursors and the
/// bookkeeping. Without it a million one-letter entries would weigh nothing.
const ITEM_OVERHEAD: usize = 64;

/// What kind of edit produced a change. Only the first three can merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Typed,
    Backspaced,
    Deleted,
    /// Paste, Enter, replacing a selection, indent: always its own entry.
    Other,
}

struct Entry {
    change: Change,
    kind: Kind,
    at: Instant,
    /// Where the cursor was when the entry was last extended.
    cursor_after: Cursor,
    /// No more edits may be merged into this one.
    closed: bool,
    before: u64,
    after: u64,
    bytes: usize,
}

#[derive(Default)]
pub struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    bytes: usize,
    next_state: u64,
    current: u64,
    saved: u64,
}

fn weigh(change: &Change) -> usize {
    change
        .items
        .iter()
        .map(|item| item.text.len() + ITEM_OVERHEAD)
        .sum()
}

impl History {
    /// Records `change`, merging it into the entry on top when it continues it.
    ///
    /// `closes` ends the group after this change (a space, for instance).
    pub fn record(
        &mut self,
        change: Change,
        kind: Kind,
        cursor_before: Cursor,
        cursor_after: Cursor,
        closes: bool,
        now: Instant,
    ) {
        if change.items.is_empty() {
            return;
        }
        // A new edit forks the history: what was undone can no longer be redone.
        self.redo.clear();

        let state = self.fresh_state();
        let added = weigh(&change);

        let merge = kind != Kind::Other
            && self.undo.back().is_some_and(|top| {
                !top.closed
                    && top.kind == kind
                    && top.cursor_after == cursor_before
                    && now.saturating_duration_since(top.at) <= GROUP_WINDOW
            });

        if merge {
            let top = self.undo.back_mut().expect("checked above");
            top.change.items.extend(change.items);
            top.cursor_after = cursor_after;
            top.at = now;
            top.closed = closes;
            top.after = state;
            top.bytes += added;
        } else {
            self.undo.push_back(Entry {
                change,
                kind,
                at: now,
                cursor_after,
                closed: closes || kind == Kind::Other,
                before: self.current,
                after: state,
                bytes: added,
            });
        }
        self.bytes += added;
        self.current = state;
        self.evict();
    }

    fn fresh_state(&mut self) -> u64 {
        self.next_state += 1;
        self.next_state
    }

    fn evict(&mut self) {
        while self.bytes > HISTORY_CAP_BYTES && self.undo.len() > 1 {
            if let Some(oldest) = self.undo.pop_front() {
                self.bytes -= oldest.bytes;
            }
        }
    }

    /// The next edit starts a new entry. Called on every movement, click and
    /// selection change, and after undo, redo and save.
    pub fn break_group(&mut self) {
        if let Some(top) = self.undo.back_mut() {
            top.closed = true;
        }
    }

    /// The change to apply to undo the last entry, already reversed.
    pub fn take_undo(&mut self) -> Option<Change> {
        let mut entry = self.undo.pop_back()?;
        self.bytes -= entry.bytes;
        entry.change.reverse();
        self.current = entry.before;
        let change = entry.change.clone();
        self.redo.push(entry);
        Some(change)
    }

    /// The change to apply to redo what was undone.
    pub fn take_redo(&mut self) -> Option<Change> {
        let mut entry = self.redo.pop()?;
        entry.change.reverse();
        entry.closed = true;
        self.current = entry.after;
        let change = entry.change.clone();
        self.bytes += entry.bytes;
        self.undo.push_back(entry);
        Some(change)
    }

    /// The number of the text as it is now. Saving captures it together with the
    /// text it writes, so edits made while the write is in flight stay dirty.
    pub fn state(&mut self) -> u64 {
        // Whatever is saved has to stay a state the history can return to.
        self.break_group();
        self.current
    }

    /// The state number now, without closing the group (see [`Self::state`]).
    pub fn current(&self) -> u64 {
        self.current
    }

    pub fn mark_saved(&mut self, state: u64) {
        self.saved = state;
    }

    pub fn is_clean(&self) -> bool {
        self.current == self.saved
    }

    #[cfg(test)]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    #[cfg(test)]
    pub fn entries(&self) -> usize {
        self.undo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic_text::ChangeItem;

    fn change(text: &str) -> Change {
        Change {
            items: vec![ChangeItem {
                start: Cursor::new(0, 0),
                end: Cursor::new(0, text.len()),
                text: text.to_string(),
                insert: true,
            }],
        }
    }

    fn at(n: usize) -> Cursor {
        Cursor::new(0, n)
    }

    #[test]
    fn typing_in_a_row_is_one_entry_until_a_space_closes_it() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Typed, at(0), at(1), false, now);
        history.record(change("b"), Kind::Typed, at(1), at(2), false, now);
        history.record(change(" "), Kind::Typed, at(2), at(3), true, now);
        history.record(change("c"), Kind::Typed, at(3), at(4), false, now);
        assert_eq!(history.entries(), 2);
    }

    #[test]
    fn a_pause_starts_a_new_entry() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Typed, at(0), at(1), false, now);
        let later = now + GROUP_WINDOW + Duration::from_millis(1);
        history.record(change("b"), Kind::Typed, at(1), at(2), false, later);
        assert_eq!(history.entries(), 2);
    }

    #[test]
    fn a_movement_or_a_non_contiguous_edit_starts_a_new_entry() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Typed, at(0), at(1), false, now);
        history.break_group();
        history.record(change("b"), Kind::Typed, at(1), at(2), false, now);
        assert_eq!(history.entries(), 2);
        // Contiguity: this edit starts somewhere the last one did not end.
        history.record(change("c"), Kind::Typed, at(9), at(10), false, now);
        assert_eq!(history.entries(), 3);
    }

    #[test]
    fn other_edits_never_merge() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("paste"), Kind::Other, at(0), at(5), false, now);
        history.record(change("more"), Kind::Other, at(5), at(9), false, now);
        assert_eq!(history.entries(), 2);
    }

    #[test]
    fn undoing_back_to_the_saved_state_is_clean() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Typed, at(0), at(1), false, now);
        let saved = history.state();
        history.mark_saved(saved);
        assert!(history.is_clean());
        // Typing after the save must not merge into the saved entry.
        history.record(change("b"), Kind::Typed, at(1), at(2), false, now);
        assert!(!history.is_clean());
        assert_eq!(history.entries(), 2);
        history.take_undo().unwrap();
        assert!(history.is_clean());
        history.take_undo().unwrap();
        assert!(!history.is_clean());
        history.take_redo().unwrap();
        assert!(history.is_clean());
    }

    #[test]
    fn an_edit_while_a_save_is_in_flight_stays_dirty() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Other, at(0), at(1), false, now);
        let in_flight = history.state();
        history.record(change("b"), Kind::Other, at(1), at(2), false, now);
        history.mark_saved(in_flight);
        assert!(!history.is_clean());
    }

    #[test]
    fn a_new_edit_after_an_undo_drops_the_redo() {
        let mut history = History::default();
        let now = Instant::now();
        history.record(change("a"), Kind::Other, at(0), at(1), false, now);
        history.take_undo().unwrap();
        assert!(history.can_redo());
        history.record(change("b"), Kind::Other, at(0), at(1), false, now);
        assert!(!history.can_redo());
    }

    #[test]
    fn the_cap_drops_the_oldest_but_keeps_the_last_entry() {
        let mut history = History::default();
        let now = Instant::now();
        let big = "x".repeat(HISTORY_CAP_BYTES / 2);
        for _ in 0..5 {
            history.record(change(&big), Kind::Other, at(0), at(1), false, now);
        }
        assert!(history.bytes() <= HISTORY_CAP_BYTES);
        assert!(history.entries() >= 1 && history.entries() < 5);

        // One entry beyond the cap by itself is still undoable.
        let mut single = History::default();
        let huge = "y".repeat(HISTORY_CAP_BYTES * 2);
        single.record(change(&huge), Kind::Other, at(0), at(1), false, now);
        assert_eq!(single.entries(), 1);
        assert!(single.take_undo().is_some());
    }
}
