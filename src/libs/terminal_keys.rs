//! Translation of a key into the bytes the remote terminal expects.
//!
//! Slint delivers the key's text, and for the special ones it delivers a
//! private-use-area code point — arrow up is `U+F700`, not an escape
//! sequence. Sending that raw produces the `?` that shows up in the shell: the server
//! receives UTF-8 of a character that means nothing to it.
//!
//! Modified special keys follow xterm: `CSI 1 ; <m> <final>`, or `CSI <n> ; <m> ~` for the
//! tilde keys, with `m = 1 + shift + 2*alt + 4*ctrl`.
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

/// What a special key sends, before any modifier is applied.
enum Sequence {
    /// A key with one fixed answer. Alt prefixes ESC; other modifiers change nothing.
    Fixed(&'static str),
    /// `CSI <final>`, or `CSI 1 ; <m> <final>` when modified: arrows, Home, End.
    Csi(char),
    /// `CSI <n> ~`, or `CSI <n> ; <m> ~` when modified: Insert, Delete, Page keys, F5-F12.
    Tilde(u8),
    /// `SS3 <final>`, or `CSI 1 ; <m> <final>` when modified: F1-F4.
    Ss3(char),
}

/// The bytes to send over the channel.
///
/// Returns empty when the key produces nothing — a lone modifier, for
/// example.
pub fn encode(text: &str, ctrl: bool, alt: bool, shift: bool) -> Vec<u8> {
    let Some(first) = text.chars().next() else {
        return Vec::new();
    };

    // Word-wise editing is decided before the generic tables: these are the
    // readline bindings people expect from "hold Ctrl to move or erase fast".
    if let Some(bytes) = word_editing(first, ctrl, alt, shift) {
        return bytes;
    }

    // Special keys become an ANSI sequence. The remote terminal understands
    // nothing else, and that is what makes the arrows walk through the history.
    if let Some(sequence) = special(first) {
        return modified(sequence, ctrl, alt, shift);
    }

    // AltGr. On Windows the system reports it as Ctrl+Alt together, and the text
    // already carries the resolved character (`@`, `/`, `?` on a Brazilian
    // keyboard). Treating that as a control combination turned every one of them
    // into ESC plus the character. A real Ctrl+Alt+letter stays a combination:
    // AltGr never produces an ASCII letter.
    if ctrl && alt && !first.is_control() && !first.is_ascii_alphabetic() {
        return text.as_bytes().to_vec();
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

/// Ctrl+Backspace, Ctrl+Delete and Alt+Left/Right, which readline reads as words.
///
/// Slint may deliver Ctrl+Backspace as `U+0008` (its own Backspace) or, on
/// Windows, as `U+007F` — which is also its Delete, so that spelling cannot be told
/// apart and is read as Ctrl+Delete.
fn word_editing(first: char, ctrl: bool, alt: bool, shift: bool) -> Option<Vec<u8>> {
    match first {
        key::BACKSPACE if ctrl && !alt => Some(b"\x17".to_vec()),
        key::DELETE if ctrl && !alt => Some(b"\x1bd".to_vec()),
        key::LEFT if alt && !ctrl && !shift => Some(b"\x1bb".to_vec()),
        key::RIGHT if alt && !ctrl && !shift => Some(b"\x1bf".to_vec()),
        _ => None,
    }
}

/// The xterm modifier parameter: `1 + shift + 2*alt + 4*ctrl`.
fn modifier(ctrl: bool, alt: bool, shift: bool) -> u8 {
    1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl)
}

/// Applies the modifiers to a special key, following xterm's encoding.
fn modified(sequence: Sequence, ctrl: bool, alt: bool, shift: bool) -> Vec<u8> {
    use Sequence::{Csi, Fixed, Ss3, Tilde};
    let m = modifier(ctrl, alt, shift);
    let text = match sequence {
        Fixed(fixed) => return with_alt(fixed.as_bytes().to_vec(), alt),
        Csi(last) if m == 1 => format!("\x1b[{last}"),
        Ss3(last) if m == 1 => format!("\x1bO{last}"),
        Tilde(n) if m == 1 => format!("\x1b[{n}~"),
        Csi(last) | Ss3(last) => format!("\x1b[1;{m}{last}"),
        Tilde(n) => format!("\x1b[{n};{m}~"),
    };
    text.into_bytes()
}

/// The escape sequence of a special key.
fn special(key: char) -> Option<Sequence> {
    use Sequence::{Csi, Fixed, Tilde};
    Some(match key {
        key::UP => Csi('A'),
        key::DOWN => Csi('B'),
        key::RIGHT => Csi('C'),
        key::LEFT => Csi('D'),
        key::HOME => Csi('H'),
        key::END => Csi('F'),
        key::INSERT => Tilde(2),
        key::DELETE => Tilde(3),
        key::PAGE_UP => Tilde(5),
        key::PAGE_DOWN => Tilde(6),
        // Backspace sends DEL, not BS: that is what OpenSSH and readline expect,
        // and sending BS makes the key erase nothing in many shells.
        key::BACKSPACE => Fixed("\x7f"),
        key::TAB => Fixed("\t"),
        key::RETURN => Fixed("\r"),
        key::ESCAPE => Fixed("\x1b"),
        key::BACKTAB => Fixed("\x1b[Z"),
        other => return function_key(other),
    })
}

/// F1 to F12, with xterm's numbers (the gaps at 16 and 22 are historical).
fn function_key(key: char) -> Option<Sequence> {
    use Sequence::{Ss3, Tilde};
    let index = (key as u32).checked_sub(key::F1 as u32)?;
    Some(match index {
        0 => Ss3('P'),
        1 => Ss3('Q'),
        2 => Ss3('R'),
        3 => Ss3('S'),
        4 => Tilde(15),
        5 => Tilde(17),
        6 => Tilde(18),
        7 => Tilde(19),
        8 => Tilde(20),
        9 => Tilde(21),
        10 => Tilde(23),
        11 => Tilde(24),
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
        assert_eq!(encode("a", false, false, false), b"a");
        assert_eq!(encode("ç", false, false, false), "ç".as_bytes());
    }

    /// The arrows become an ANSI sequence, not Slint's private code point.
    ///
    /// Sending `U+F700` raw was what made the shell show `?` and not walk through
    /// the history.
    #[test]
    fn arrows_become_ansi_sequences() {
        assert_eq!(encode("\u{F700}", false, false, false), b"\x1b[A");
        assert_eq!(encode("\u{F701}", false, false, false), b"\x1b[B");
        assert_eq!(encode("\u{F703}", false, false, false), b"\x1b[C");
        assert_eq!(encode("\u{F702}", false, false, false), b"\x1b[D");
    }

    /// A Ctrl+C that ALREADY arrived resolved must not be transformed again.
    ///
    /// It was the garbage-on-screen defect: "letter minus 64" on a `U+0003` gives
    /// 195, which starts a UTF-8 sequence and comes out as two replacement
    /// characters.
    #[test]
    fn an_already_resolved_control_char_is_not_touched() {
        assert_eq!(encode("\u{3}", true, false, false), vec![3]);
        assert_eq!(encode("\u{1}", true, false, false), vec![1]);
    }

    /// Ctrl+letter that arrived as a letter becomes the control code.
    #[test]
    fn ctrl_with_a_letter_becomes_a_control_code() {
        assert_eq!(encode("c", true, false, false), vec![3]);
        assert_eq!(encode("C", true, false, false), vec![3]);
        assert_eq!(encode("a", true, false, false), vec![1]);
        assert_eq!(encode("d", true, false, false), vec![4]);
    }

    /// Alt puts ESC in front.
    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(encode("b", false, true, false), vec![0x1b, b'b']);
        assert_eq!(encode("\u{F702}", false, true, true), b"\x1b[1;4D");
    }

    /// Backspace sends DEL: BS erases nothing in many shells.
    #[test]
    fn backspace_sends_del() {
        assert_eq!(encode("\u{0008}", false, false, false), vec![0x7f]);
    }

    #[test]
    fn enter_and_tab_send_what_the_shell_expects() {
        assert_eq!(encode("\u{000a}", false, false, false), b"\r");
        assert_eq!(encode("\u{0009}", false, false, false), b"\t");
    }

    #[test]
    fn function_keys_are_mapped() {
        assert_eq!(encode("\u{F704}", false, false, false), b"\x1bOP");
        assert_eq!(encode("\u{F70F}", false, false, false), b"\x1b[24~");
    }

    /// A key without text sends nothing: a lone modifier is not input.
    #[test]
    fn an_empty_key_sends_nothing() {
        assert!(encode("", false, false, false).is_empty());
        assert!(encode("", true, true, false).is_empty());
    }

    fn key(text: &str, ctrl: bool, alt: bool, shift: bool) -> Vec<u8> {
        encode(text, ctrl, alt, shift)
    }

    /// xterm: `CSI 1 ; <m> <final>` with m = 1 + shift + 2*alt + 4*ctrl.
    #[test]
    fn modified_arrows_carry_the_xterm_parameter() {
        assert_eq!(key("\u{F703}", true, false, false), b"\x1b[1;5C");
        assert_eq!(key("\u{F702}", true, false, false), b"\x1b[1;5D");
        assert_eq!(key("\u{F702}", false, false, true), b"\x1b[1;2D");
        assert_eq!(key("\u{F700}", true, false, true), b"\x1b[1;6A");
        assert_eq!(key("\u{F700}", false, true, false), b"\x1b[1;3A");
        assert_eq!(key("\u{F701}", true, true, true), b"\x1b[1;8B");
        assert_eq!(key("\u{F729}", true, false, false), b"\x1b[1;5H");
        assert_eq!(key("\u{F72B}", false, false, true), b"\x1b[1;2F");
    }

    /// Insert, Delete and the page keys put the parameter before the tilde.
    #[test]
    fn modified_tilde_keys_put_the_parameter_before_the_tilde() {
        assert_eq!(key("\u{F72C}", true, false, false), b"\x1b[5;5~");
        assert_eq!(key("\u{F72D}", false, false, true), b"\x1b[6;2~");
        assert_eq!(key("\u{F727}", true, false, true), b"\x1b[2;6~");
        // Delete is U+007F: with Shift or Alt it is the tilde key; with Ctrl it is
        // the word kill below.
        assert_eq!(key("\u{7f}", false, false, true), b"\x1b[3;2~");
        assert_eq!(key("\u{7f}", false, true, false), b"\x1b[3;3~");
    }

    #[test]
    fn modified_function_keys_follow_xterm() {
        assert_eq!(key("\u{F704}", true, false, false), b"\x1b[1;5P");
        assert_eq!(key("\u{F707}", false, false, true), b"\x1b[1;2S");
        assert_eq!(key("\u{F708}", true, false, false), b"\x1b[15;5~");
        assert_eq!(key("\u{F70F}", false, true, false), b"\x1b[24;3~");
    }

    /// Ctrl+Backspace kills the previous word (^W), however Slint spelled it.
    #[test]
    fn ctrl_backspace_kills_the_previous_word() {
        assert_eq!(key("\u{8}", true, false, false), vec![0x17]);
        // Alt+Backspace stays ESC DEL, readline's backward-kill-word.
        assert_eq!(key("\u{8}", false, true, false), vec![0x1b, 0x7f]);
    }

    /// Ctrl+Delete is readline's kill-word: Alt+d.
    #[test]
    fn ctrl_delete_kills_the_next_word() {
        assert_eq!(key("\u{7f}", true, false, false), b"\x1bd");
    }

    /// Alt+Left and Alt+Right are readline's word motions (Mac habit).
    #[test]
    fn alt_left_and_right_move_by_word() {
        assert_eq!(key("\u{F702}", false, true, false), b"\x1bb");
        assert_eq!(key("\u{F703}", false, true, false), b"\x1bf");
    }

    /// Unmodified keys keep their short forms.
    #[test]
    fn unmodified_special_keys_keep_the_short_forms() {
        assert_eq!(key("\u{F729}", false, false, false), b"\x1b[H");
        assert_eq!(key("\u{7f}", false, false, false), b"\x1b[3~");
        assert_eq!(key("\u{F72C}", false, false, false), b"\x1b[5~");
    }

    /// AltGr arrives as Ctrl+Alt: the character it made must pass untouched.
    #[test]
    fn altgr_characters_are_not_control_combinations() {
        assert_eq!(key("@", true, true, false), b"@");
        assert_eq!(key("/", true, true, false), b"/");
        assert_eq!(key("€", true, true, false), "€".as_bytes());
        assert_eq!(key("[", true, true, false), b"[");
        // A real Ctrl+Alt+letter is still a combination.
        assert_eq!(key("c", true, true, false), vec![0x1b, 3]);
    }

    /// A composed accent typed directly is plain UTF-8.
    #[test]
    fn composed_accents_pass_through() {
        assert_eq!(key("ã", false, false, false), "ã".as_bytes());
        assert_eq!(key("ç", false, false, true), "ç".as_bytes());
    }
}

// The choice between "application shortcut" and "input for the shell" used to live here,
// in a `resolve` function with the combinations fixed in code. It moved to
// `libs/shortcuts.rs` when shortcuts became configurable: two
// tables, one fixed here and another editable there, would give the user a field that
// promises to change a key that another file would keep intercepting.
