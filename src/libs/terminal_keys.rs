//! Translation of a key into the bytes the remote terminal expects.
//!
//! Slint delivers the key's text, and for the special ones it delivers a
//! private-use-area code point — arrow up is `U+F700`, not an escape
//! sequence. Sending that raw produces the `?` that shows up in the shell: the server
//! receives UTF-8 of a character that means nothing to it.
//!
//! Ctrl combinations already arrive resolved. Transforming them again is what
//! produced garbage in place of `^C`: applying "letter minus 64" to a `U+0003` that
//! was already the control character gives 195, which starts a UTF-8 sequence.

/// Codes Slint uses for the keys that have no text.
mod key {
    pub const BACKSPACE: char = '\u{0008}';
    pub const TAB: char = '\u{0009}';
    pub const RETURN: char = '\u{000a}';
    pub const ESCAPE: char = '\u{001b}';
    pub const BACKTAB: char = '\u{0019}';
    pub const DELETE: char = '\u{007f}';
    pub const UP: char = '\u{F700}';
    pub const DOWN: char = '\u{F701}';
    pub const LEFT: char = '\u{F702}';
    pub const RIGHT: char = '\u{F703}';
    pub const INSERT: char = '\u{F727}';
    pub const HOME: char = '\u{F729}';
    pub const END: char = '\u{F72B}';
    pub const PAGE_UP: char = '\u{F72C}';
    pub const PAGE_DOWN: char = '\u{F72D}';
    /// F1 is the first; the rest follow in sequence.
    pub const F1: char = '\u{F704}';
}

/// The bytes to send over the channel.
///
/// Returns empty when the key produces nothing — a lone modifier, for
/// example.
pub fn encode(text: &str, ctrl: bool, alt: bool) -> Vec<u8> {
    let Some(first) = text.chars().next() else {
        return Vec::new();
    };

    // Special keys become an ANSI sequence. The remote terminal understands
    // nothing else, and that is what makes the arrows walk through the history.
    if let Some(sequence) = special(first) {
        return with_alt(sequence.as_bytes().to_vec(), alt);
    }

    // Ctrl+letter: Slint already delivers the control character on most
    // systems. We only translate when the letter still came through.
    if ctrl {
        if (first as u32) < 0x20 {
            return with_alt(text.as_bytes().to_vec(), alt);
        }
        if let Some(code) = control_code(first) {
            return with_alt(vec![code], alt);
        }
    }

    with_alt(text.as_bytes().to_vec(), alt)
}

/// The escape sequence of a special key.
fn special(key: char) -> Option<&'static str> {
    Some(match key {
        key::UP => "\x1b[A",
        key::DOWN => "\x1b[B",
        key::RIGHT => "\x1b[C",
        key::LEFT => "\x1b[D",
        key::HOME => "\x1b[H",
        key::END => "\x1b[F",
        key::INSERT => "\x1b[2~",
        key::DELETE => "\x1b[3~",
        key::PAGE_UP => "\x1b[5~",
        key::PAGE_DOWN => "\x1b[6~",
        // Backspace sends DEL, not BS: that is what OpenSSH and readline expect,
        // and sending BS makes the key erase nothing in many shells.
        key::BACKSPACE => "\x7f",
        key::TAB => "\t",
        key::RETURN => "\r",
        key::ESCAPE => "\x1b",
        key::BACKTAB => "\x1b[Z",
        other => return function_key(other),
    })
}

/// F1 to F12.
fn function_key(key: char) -> Option<&'static str> {
    let index = (key as u32).checked_sub(key::F1 as u32)?;
    Some(match index {
        0 => "\x1bOP",
        1 => "\x1bOQ",
        2 => "\x1bOR",
        3 => "\x1bOS",
        4 => "\x1b[15~",
        5 => "\x1b[17~",
        6 => "\x1b[18~",
        7 => "\x1b[19~",
        8 => "\x1b[20~",
        9 => "\x1b[21~",
        10 => "\x1b[23~",
        11 => "\x1b[24~",
        _ => return None,
    })
}

/// The control character of a letter: Ctrl+A is 1, Ctrl+C is 3.
fn control_code(key: char) -> Option<u8> {
    let upper = key.to_ascii_uppercase();
    match upper {
        'A'..='Z' => Some(upper as u8 - b'A' + 1),
        '[' => Some(27),
        '\\' => Some(28),
        ']' => Some(29),
        ' ' => Some(0),
        _ => None,
    }
}

/// Alt is ESC before the sequence, which is how the terminal transmits it.
fn with_alt(mut bytes: Vec<u8>, alt: bool) -> Vec<u8> {
    if alt && !bytes.is_empty() {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        out.push(0x1b);
        out.append(&mut bytes);
        return out;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(encode("a", false, false), b"a");
        assert_eq!(encode("ç", false, false), "ç".as_bytes());
    }

    /// The arrows become an ANSI sequence, not Slint's private code point.
    ///
    /// Sending `U+F700` raw was what made the shell show `?` and not walk through
    /// the history.
    #[test]
    fn arrows_become_ansi_sequences() {
        assert_eq!(encode("\u{F700}", false, false), b"\x1b[A");
        assert_eq!(encode("\u{F701}", false, false), b"\x1b[B");
        assert_eq!(encode("\u{F703}", false, false), b"\x1b[C");
        assert_eq!(encode("\u{F702}", false, false), b"\x1b[D");
    }

    /// A Ctrl+C that ALREADY arrived resolved must not be transformed again.
    ///
    /// It was the garbage-on-screen defect: "letter minus 64" on a `U+0003` gives
    /// 195, which starts a UTF-8 sequence and comes out as two replacement
    /// characters.
    #[test]
    fn an_already_resolved_control_char_is_not_touched() {
        assert_eq!(encode("\u{3}", true, false), vec![3]);
        assert_eq!(encode("\u{1}", true, false), vec![1]);
    }

    /// Ctrl+letter that arrived as a letter becomes the control code.
    #[test]
    fn ctrl_with_a_letter_becomes_a_control_code() {
        assert_eq!(encode("c", true, false), vec![3]);
        assert_eq!(encode("C", true, false), vec![3]);
        assert_eq!(encode("a", true, false), vec![1]);
        assert_eq!(encode("d", true, false), vec![4]);
    }

    /// Alt puts ESC in front.
    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(encode("b", false, true), vec![0x1b, b'b']);
        assert_eq!(encode("\u{F702}", false, true), b"\x1b\x1b[D");
    }

    /// Backspace sends DEL: BS erases nothing in many shells.
    #[test]
    fn backspace_sends_del() {
        assert_eq!(encode("\u{0008}", false, false), vec![0x7f]);
    }

    #[test]
    fn enter_and_tab_send_what_the_shell_expects() {
        assert_eq!(encode("\u{000a}", false, false), b"\r");
        assert_eq!(encode("\u{0009}", false, false), b"\t");
    }

    #[test]
    fn function_keys_are_mapped() {
        assert_eq!(encode("\u{F704}", false, false), b"\x1bOP");
        assert_eq!(encode("\u{F70F}", false, false), b"\x1b[24~");
    }

    /// A key without text sends nothing: a lone modifier is not input.
    #[test]
    fn an_empty_key_sends_nothing() {
        assert!(encode("", false, false).is_empty());
        assert!(encode("", true, true).is_empty());
    }
}

// The choice between "application shortcut" and "input for the shell" used to live here,
// in a `resolve` function with the combinations fixed in code. It moved to
// `libs/shortcuts.rs` when shortcuts became configurable: two
// tables, one fixed here and another editable there, would give the user a field that
// promises to change a key that another file would keep intercepting.
