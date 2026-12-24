//! What a write in progress has already put on the server.
//!
//! Kept apart from the verbs because it is the one piece of state a
//! transfer carries between messages, and the one place a mistake
//! writes a corrupt file that reports success.

use std::collections::HashMap;
use std::sync::Mutex;

use super::requests::Refusal;

/// Writes in flight on one connection, by destination path.
#[derive(Default)]
pub(super) struct Uploads(Mutex<HashMap<String, u64>>);

impl Uploads {
    /// Records how much of a destination has been written, and answers
    /// whether the offset continues it.
    ///
    /// Out of order is refused rather than padded: a gap filled with
    /// zeros is a corrupt file that reports success.
    pub(super) fn advance(&self, path: &str, offset: u64, added: u64) -> Result<(), Refusal> {
        let mut writes = self.0.lock().unwrap_or_else(|held| held.into_inner());
        let done = writes.get(path).copied().unwrap_or(0);
        let expected = if offset == 0 { 0 } else { done };
        if offset != expected {
            return Err(Refusal(format!(
                "This write is at byte {done}, not {offset}. Send from {done}, or start again at 0."
            )));
        }
        writes.insert(path.to_string(), offset + added);
        Ok(())
    }

    pub(super) fn finish(&self, path: &str) {
        self.0
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .remove(path);
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::part_of;
    use super::*;

    #[test]
    fn a_write_in_progress_has_a_name_that_says_so() {
        assert_eq!(part_of("/srv/app.tar"), "/srv/app.tar.openptl-part");
    }

    /// Out of order is refused rather than padded: a gap filled with
    /// zeros is a corrupt file that reported success.
    #[test]
    fn a_piece_out_of_order_is_refused_and_names_the_place() {
        let uploads = Uploads::default();
        uploads.advance("/f", 0, 100).expect("the first piece");
        let refused = uploads
            .advance("/f", 500, 10)
            .expect_err("a gap must not pass");
        assert!(refused.0.contains("100"), "{}", refused.0);
    }

    #[test]
    fn pieces_in_order_are_accepted() {
        let uploads = Uploads::default();
        uploads.advance("/f", 0, 100).expect("first");
        uploads.advance("/f", 100, 50).expect("second");
        uploads.advance("/f", 150, 1).expect("third");
    }

    /// Starting again at zero is always allowed: that is how a client
    /// recovers from a transfer it abandoned.
    #[test]
    fn starting_again_from_zero_is_allowed() {
        let uploads = Uploads::default();
        uploads.advance("/f", 0, 100).expect("first");
        uploads.advance("/f", 0, 10).expect("it starts over");
        uploads.advance("/f", 10, 10).expect("and continues");
    }

    #[test]
    fn finishing_forgets_the_write() {
        let uploads = Uploads::default();
        uploads.advance("/f", 0, 100).expect("first");
        uploads.finish("/f");
        uploads
            .advance("/f", 100, 1)
            .expect_err("the count is gone, so 100 is a gap");
    }

    /// Two destinations do not share a count.
    #[test]
    fn writes_to_different_paths_are_independent() {
        let uploads = Uploads::default();
        uploads.advance("/a", 0, 100).expect("a");
        uploads.advance("/b", 0, 7).expect("b");
        uploads.advance("/a", 100, 1).expect("a continues");
        uploads.advance("/b", 7, 1).expect("b continues");
    }
}
