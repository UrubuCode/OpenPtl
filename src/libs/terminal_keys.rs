//! Translation of a key into the bytes the remote terminal expects.
//!
//! Slint delivers the key's text, and for the special ones it delivers a
//! private-use-area code point — arrow up is `U+F700`, not an escape
//! sequence. Sending that raw produces the `?` that shows up in the shell: the server
//! receives UTF-8 of a character that means nothing to it.
//!
//! The tables follow xterm.js, `src/common/input/Keyboard.ts`, cited by line
//! where a sequence comes from there. Where this file deliberately differs the
//! comment says so.
//!
//! Modified special keys follow xterm: `CSI 1 ; <m> <final>`, or `CSI <n> ; <m> ~` for the
//! tilde keys, with `m = 1 + shift + 2*alt + 4*ctrl`. Slint reports no Meta/Super
//! in this callback, so xterm.js's fourth bit (`Keyboard.ts:52`) is never set.
//!
//! Ctrl combinations may arrive resolved or as the plain letter, depending on the
//! platform. Transforming a resolved one again is what produced garbage in place
//! of `^C`: "letter minus 64" on a `U+0003` that was already the control
//! character gives 195, which starts a UTF-8 sequence.
//!
//! ## Keyboard layouts
//!
//! The text Slint hands over is already what the layout produced, so `?` on
//! AltGr+W of an ABNT2 keyboard arrives as `?`. On Windows, Slint also clears
//! Ctrl and Alt from the modifiers when the system turned Ctrl+Alt into AltGr
//! (`i-slint-core` `input.rs`, `modifiers_for`: it compares the text with the text
//! the key makes without modifiers). So a Ctrl+Alt that reaches `encode` is a
//! chord, and the guard below is only a safety net for backends that cannot tell.
//! Dead keys compose in the system (`WM_DEADCHAR` then `WM_CHAR` in winit), so
//! `´` then `a` arrives as a single `á`.

use alacritty_terminal::term::TermMode;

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

/// What the program running in the terminal asked for, as far as keys go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMode {
    /// `DECCKM`: arrows, Home and End are `ESC O x` instead of `ESC [ x`.
    pub app_cursor: bool,
    /// A full-screen program (vim, less) owns the screen. It does not read
    /// the readline word shortcuts, and it has no scrollback to page through.
    pub alt_screen: bool,
    /// macOS: Option composes characters (`Option+w` is `∑`) rather than
    /// acting as Meta, which is xterm.js's default without `macOptionIsMeta`
    /// (`Keyboard.ts:333-334`).
    pub option_composes: bool,
}

impl KeyMode {
    pub fn from_term(mode: TermMode) -> Self {
        Self {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            option_composes: cfg!(target_os = "macos"),
        }
    }
}

/// A key the interface handles itself instead of sending to the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalAction {
    /// Shift+PageUp / Shift+PageDown scroll the history by a screen,
    /// `Keyboard.ts:207-210` and `217-220`; the handler is
    /// `CoreBrowserTerminal.ts:882-884`. On the alternate screen there is no
    /// history, so the key goes to the program as a sequence instead.
    ScrollPage { up: bool },
    /// Ctrl+Insert, the traditional copy: `Keyboard.ts:173-177` says Ctrl or
    /// Shift with Insert are copy and paste on some systems and sends nothing.
    Copy,
    /// Shift+Insert, the traditional paste.
    Paste,
}

/// Whether the key is one the interface answers by itself.
pub fn local_action(
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    mode: KeyMode,
) -> Option<LocalAction> {
    let first = text.chars().next()?;
    match first {
        key::PAGE_UP if shift && !mode.alt_screen => Some(LocalAction::ScrollPage { up: true }),
        key::PAGE_DOWN if shift && !mode.alt_screen => Some(LocalAction::ScrollPage { up: false }),
        key::INSERT if shift && !ctrl && !alt => Some(LocalAction::Paste),
        key::INSERT if ctrl && !shift && !alt => Some(LocalAction::Copy),
        _ => None,
    }
}

/// What a special key sends, before any modifier is applied.
enum Sequence {
    /// A key with one fixed answer. Alt prefixes ESC; other modifiers change nothing.
    Fixed(&'static str),
    /// `CSI <final>`, or `CSI 1 ; <m> <final>` when modified: arrows, Home, End.
    /// In application cursor mode the unmodified form is `SS3 <final>`.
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
pub fn encode(text: &str, ctrl: bool, alt: bool, shift: bool, mode: KeyMode) -> Vec<u8> {
    let Some(first) = text.chars().next() else {
        return Vec::new();
    };

    // Word-wise editing is decided before the generic tables: these are the
    // readline bindings people expect from "hold Ctrl to move or erase fast".
    if let Some(bytes) = word_editing(first, ctrl, alt, shift, mode) {
        return bytes;
    }

    // Special keys become an ANSI sequence. The remote terminal understands
    // nothing else, and that is what makes the arrows walk through the history.
    if let Some(sequence) = special(first) {
        return modified(sequence, ctrl, alt, shift, mode);
    }

    // A key Slint names with a private-use code point and this table does not
    // know (F13-F24, Menu, PrintScreen...) sends nothing: its raw UTF-8 means
    // nothing to the server and showed up in the shell as a stray character.
    if ('\u{F700}'..='\u{F8FF}').contains(&first) {
        return Vec::new();
    }

    // AltGr, when the backend still reports it as Ctrl+Alt. Slint already
    // clears both on Windows when the system made a character out of it (see the
    // module note), so this is a net, not the mechanism. Only a character no
    // chord could mean passes: anything non-ASCII, or ASCII punctuation. A letter,
    // a digit or the space is a real Ctrl+Alt chord.
    if ctrl && alt && layout_character(first) {
        return text.as_bytes().to_vec();
    }

    // macOS: Option composes (`Keyboard.ts:333-334`), so the text is already
    // final and an ESC in front of it would be wrong.
    if alt && !ctrl && mode.option_composes && !first.is_ascii() {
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

    // A layout character with Alt and no Ctrl is TEXT, not Meta.
    //
    // This is the owner's own report: on ABNT2 the `?` is AltGr+W, and it
    // was arriving as `ESC ?` -- which readline reads as possible-completions.
    // A character he cannot type is a terminal he cannot use.
    //
    // Why it needs deciding here at all: Slint tells AltGr from a real Ctrl+Alt
    // by comparing the text with the text the key gives unmodified, and clears
    // both modifiers when they differ. But that check only runs for the
    // Ctrl+Alt shape (`i-slint-core/input.rs`, `modifiers_for`). When the right
    // Alt is reported as a plain Alt, no conversion is attempted and nothing
    // downstream can tell AltGr from Alt -- the information is simply not in
    // the event.
    //
    // So this is a choice, not a detection. **The cost is real:** Alt with
    // punctuation stops being Meta, so readline's `Alt+.` (insert last
    // argument) and `Alt+?` no longer reach the shell. Typing `?`, `/`, `[`
    // and `{` -- all AltGr on common layouts -- is worth more than two
    // bindings that have other spellings (`Tab Tab` lists completions).
    // Letters and digits keep Meta, so `Alt+b` and `Alt+f` are untouched.
    if alt && !ctrl && layout_character(first) {
        return text.as_bytes().to_vec();
    }

    // Alt is Meta: ESC in front, `Keyboard.ts:333-345`. xterm.js has no
    // eighth-bit mode and neither do we: setting bit 8 of a byte inside a
    // UTF-8 stream makes it invalid.
    with_alt(text.as_bytes().to_vec(), alt)
}

/// A character a layout produced, as opposed to a letter or digit a chord names.
fn layout_character(c: char) -> bool {
    !c.is_control() && c != ' ' && !c.is_ascii_alphanumeric()
}

/// Ctrl+Backspace, Ctrl+Delete and Alt+Left/Right, which readline reads as words.
///
/// Slint may deliver Ctrl+Backspace as `U+0008` (its own Backspace) or, on
/// Windows, as `U+007F` — which is also its Delete, so that spelling cannot be told
/// apart and is read as Ctrl+Delete.
///
/// This differs from xterm.js (`Keyboard.ts:86` sends `^H`, `181-182` and
/// `124-125` the modified sequences) on purpose, for the shell only. On the
/// alternate screen the program owns the keys, and there xterm.js's own
/// forms are used: vim reads `ESC b` as Escape then `b`.
fn word_editing(first: char, ctrl: bool, alt: bool, shift: bool, mode: KeyMode) -> Option<Vec<u8>> {
    if mode.alt_screen {
        return match first {
            key::BACKSPACE if ctrl && !alt => Some(b"\x08".to_vec()),
            _ => None,
        };
    }
    match first {
        key::BACKSPACE if ctrl && !alt => Some(b"\x17".to_vec()),
        key::DELETE if ctrl && !alt => Some(b"\x1bd".to_vec()),
        key::LEFT if alt && !ctrl && !shift => Some(b"\x1bb".to_vec()),
        key::RIGHT if alt && !ctrl && !shift => Some(b"\x1bf".to_vec()),
        _ => None,
    }
}

/// The xterm modifier parameter: `1 + shift + 2*alt + 4*ctrl`.
/// `Keyboard.ts:52` and the `modifiers + 1` of every modified case.
fn modifier(ctrl: bool, alt: bool, shift: bool) -> u8 {
    1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl)
}

/// Applies the modifiers to a special key, following xterm's encoding.
fn modified(sequence: Sequence, ctrl: bool, alt: bool, shift: bool, mode: KeyMode) -> Vec<u8> {
    use Sequence::{Csi, Fixed, Ss3, Tilde};
    let m = modifier(ctrl, alt, shift);
    let text = match sequence {
        Fixed(fixed) => return with_alt(fixed.as_bytes().to_vec(), alt),
        // Application cursor mode, `Keyboard.ts:126-128` (left) and the same
        // shape for up/right/down/home/end at 139-141, 152-154, 165-167,
        // 191-193 and 201-203: only the unmodified key changes form.
        Csi(last) if m == 1 && mode.app_cursor => format!("\x1bO{last}"),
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
        // Backspace sends DEL, not BS: `Keyboard.ts:86`, and what OpenSSH and
        // readline expect. Sending BS makes the key erase nothing in many shells.
        key::BACKSPACE => Fixed("\x7f"),
        key::TAB => Fixed("\t"),
        key::RETURN => Fixed("\r"),
        key::ESCAPE => Fixed("\x1b"),
        // Shift+Tab, `Keyboard.ts:93-95`.
        key::BACKTAB => Fixed("\x1b[Z"),
        other => return function_key(other),
    })
}

/// F1 to F12, with xterm's numbers (the gaps at 16 and 22 are historical):
/// `Keyboard.ts:227-311`. xterm.js stops at F12 and so does this table: the
/// numbers of F13 and above are not in the reference, and Slint's F13-F24 are
/// left unsent rather than guessed.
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

/// The control character of a key held with Ctrl: Ctrl+A is 1, Ctrl+C is 3.
fn control_code(key: char) -> Option<u8> {
    match key {
        // `Keyboard.ts:315-316`.
        'a'..='z' | 'A'..='Z' => Some(key.to_ascii_uppercase() as u8 - b'A' + 1),
        // Space is NUL, `317-318`. `@` is Ctrl+Shift+2 (`372`). Plain Ctrl+2 is
        // NUL in xterm too, but xterm.js only has it through Shift: this one is
        // an addition.
        ' ' | '@' | '2' => Some(0),
        // Ctrl+3 to Ctrl+7: ESC, FS, GS, RS, US, `319-321`.
        '3'..='7' => Some(key as u8 - b'3' + 27),
        // Ctrl+8 is DEL, `322-323`.
        '8' => Some(0x7f),
        // Ctrl+/ and Ctrl+Shift+- are US, `324-325` and `371`.
        '/' | '_' => Some(0x1f),
        // `326-331`: ESC, FS and GS.
        '[' => Some(27),
        '\\' => Some(28),
        ']' => Some(29),
        // Ctrl+Shift+6 is RS, `373`.
        '^' => Some(30),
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
#[path = "terminal_keys_tests.rs"]
mod tests;

// The choice between "application shortcut" and "input for the shell" used to live here,
// in a `resolve` function with the combinations fixed in code. It moved to
// `libs/shortcuts.rs` when shortcuts became configurable: two
// tables, one fixed here and another editable there, would give the user a field that
// promises to change a key that another file would keep intercepting.
