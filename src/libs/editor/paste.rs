//! What may enter the file from the clipboard.
//!
//! The clipboard belongs to another program. Whatever it holds must not put
//! into a server's configuration a character the person did not see: control
//! characters are dropped (a stray ESC or NUL in `sshd_config` is a bad
//! afternoon), and every kind of line break becomes the one the buffer splits
//! on, which the file's own ending replaces on the way out.

/// Why a paste was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file would grow past what the editor opens.
    TooLarge,
}

/// Characters the bidi algorithm treats as paragraph breaks while cosmic-text
/// does not split a line on them: NEL, the C0 information separators and the
/// paragraph separator. A line holding one is shaped as several bidi
/// paragraphs, and `ShapeLine::build` asserts they all share one direction, so
/// Latin + U+2029 + Hebrew aborts the interface thread. U+2028 is plain
/// whitespace to the bidi algorithm and does not have this effect.
pub fn is_hidden_break(c: char) -> bool {
    matches!(c, '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2029}')
}

/// A file's text with those characters replaced by U+FFFD, and how many were.
///
/// Replaced and not dropped: the person sees where the character was, and the
/// file is not silently shortened. Saving writes the replacement, which is why
/// the editor tells them.
pub fn from_file(text: &str) -> (std::borrow::Cow<'_, str>, usize) {
    let count = text.chars().filter(|c| is_hidden_break(*c)).count();
    if count == 0 {
        return (text.into(), 0);
    }
    let fixed = text
        .chars()
        .map(|c| if is_hidden_break(c) { '\u{FFFD}' } else { c })
        .collect();
    (std::borrow::Cow::Owned(fixed), count)
}

/// The text to insert: line breaks normalised to `\n`, tabs kept, every other
/// control character removed.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                // CRLF is one break, a lone CR is one too.
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            // A paragraph separator is a line break to whoever copied it.
            '\u{2029}' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            // The C0 and C1 blocks, DEL, and the private-use block Slint
            // borrows for non-character keys.
            c if c.is_control() => {}
            c if ('\u{E000}'..='\u{F8FF}').contains(&c) => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_one_kind() {
        assert_eq!(clean("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    #[test]
    fn controls_are_dropped_but_tabs_and_text_stay() {
        assert_eq!(clean("a\u{1b}[31m\tb\u{0}\u{7f}é€"), "a[31m\tbé€");
    }

    #[test]
    fn a_paragraph_separator_in_a_paste_is_a_line_break() {
        assert_eq!(clean("a\u{2029}\u{5d0}\u{85}b"), "a\n\u{5d0}b");
    }

    #[test]
    fn a_file_separator_is_replaced_visibly() {
        let (text, n) = from_file("a\u{2029}b\u{85}c\u{2028}d");
        assert_eq!((text.as_ref(), n), ("a\u{FFFD}b\u{FFFD}c\u{2028}d", 2));
    }

    #[test]
    fn the_private_use_block_never_reaches_the_file() {
        assert_eq!(clean("a\u{F704}b"), "ab");
    }
}
