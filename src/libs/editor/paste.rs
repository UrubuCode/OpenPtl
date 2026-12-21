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
    fn the_private_use_block_never_reaches_the_file() {
        assert_eq!(clean("a\u{F704}b"), "ab");
    }
}
