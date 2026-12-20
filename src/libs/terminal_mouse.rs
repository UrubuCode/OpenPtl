//! Mouse reporting: turns a gesture into the bytes a terminal sends.
//!
//! The question the caller asks is one: "does this gesture go to the program,
//! and as what?" The answer is a [`Routing`]:
//!
//! * `Local` - the program did not ask for this gesture (or the user held
//!   shift to take it back): the caller does its own selection / scrollback.
//! * `Swallow` - the program owns the mouse but there is nothing to send
//!   (motion inside one cell, a column the legacy encoding cannot express).
//!   The caller must NOT fall back to selection, or a click would both
//!   select text and reach the program.
//! * `Send(bytes)` - write these to the PTY. The bytes live inline, so a
//!   motion event allocates nothing.
//!
//! Encodings follow xterm's ctlseqs ("Mouse Tracking"), which alacritty
//! implements in its binary crate (not in `alacritty_terminal`, which only
//! tracks the mode flags - see `TermMode`):
//!
//! * SGR: `ESC [ < b ; col ; row M` press / motion / wheel, `m` release.
//! * Legacy: `ESC [ M` + three bytes, each offset by 32. A release has no
//!   button of its own and is sent as button 3.
//! * UTF-8 (`UTF8_MOUSE`): legacy, but a value above 95 is two UTF-8 bytes,
//!   which reaches column 2015.
//!
//! Button byte: 0 left, 1 middle, 2 right, 3 none/release (legacy), +4 shift,
//! +8 alt, +16 control, +32 motion, 64/65 wheel up/down.
//!
//! Coordinates arrive 0-based and leave 1-based.

use alacritty_terminal::term::TermMode;

/// Arrow keys sent per wheel notch on the alternate screen.
const ALT_SCROLL_LINES: usize = 3;
/// Legacy encoding: 32 offset + 1-based cell must fit one byte.
const LEGACY_MAX_CELL: usize = 223;
/// UTF-8 variant: two bytes hold up to 0x7FF, minus the 32 offset.
const UTF8_MAX_CELL: usize = 2015;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

impl Button {
    fn code(self) -> u32 {
        match self {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

impl Modifiers {
    fn bits(self) -> u32 {
        (self.shift as u32) * 4 + (self.alt as u32) * 8 + (self.control as u32) * 16
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Press(Button),
    Release(Button),
    /// Pointer moved. `held` is the button down, if any.
    Move {
        held: Option<Button>,
    },
    /// One wheel notch; `up` scrolls towards older content.
    Wheel {
        up: bool,
    },
}

/// Inline byte buffer: no heap allocation per event.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MouseBytes {
    buf: [u8; 32],
    len: u8,
}

impl MouseBytes {
    fn new() -> Self {
        Self {
            buf: [0; 32],
            len: 0,
        }
    }

    fn push(&mut self, byte: u8) {
        self.buf[self.len as usize] = byte;
        self.len += 1;
    }

    fn push_all(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf[..self.len as usize]
    }
}

impl std::fmt::Debug for MouseBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", String::from_utf8_lossy(self.as_slice()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routing {
    Local,
    Swallow,
    Send(MouseBytes),
}

/// Remembers the last reported cell so motion inside one cell is dropped.
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseEncoder {
    last_cell: Option<(usize, usize)>,
}

impl MouseEncoder {
    /// Forget the last cell (call when the pointer leaves the surface).
    pub fn reset(&mut self) {
        self.last_cell = None;
    }

    /// Route one gesture at the 0-based cell (`col`, `row`).
    pub fn route(
        &mut self,
        mode: TermMode,
        gesture: Gesture,
        mods: Modifiers,
        col: usize,
        row: usize,
    ) -> Routing {
        // Shift gives the gesture back to us, whatever the program asked.
        if mods.shift {
            return Routing::Local;
        }
        if !mode.intersects(TermMode::MOUSE_MODE) {
            return alternate_scroll(mode, gesture);
        }
        let motion = match gesture {
            Gesture::Move { held } => {
                let reported = match held {
                    Some(_) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
                    None => mode.contains(TermMode::MOUSE_MOTION),
                };
                if !reported || self.last_cell == Some((col, row)) {
                    return Routing::Swallow;
                }
                true
            }
            Gesture::Release(_) if !mode.contains(TermMode::SGR_MOUSE) => false,
            _ => false,
        };
        self.last_cell = Some((col, row));
        let sgr = mode.contains(TermMode::SGR_MOUSE);
        let (base, release) = match gesture {
            Gesture::Press(b) => (b.code(), false),
            Gesture::Release(b) => (if sgr { b.code() } else { 3 }, true),
            Gesture::Move { held } => (held.map_or(3, Button::code), false),
            Gesture::Wheel { up } => (if up { 64 } else { 65 }, false),
        };
        let code = base + mods.bits() + if motion { 32 } else { 0 };
        match encode(mode, code, release, col + 1, row + 1) {
            Some(bytes) => Routing::Send(bytes),
            None => Routing::Swallow,
        }
    }
}

fn encode(mode: TermMode, code: u32, release: bool, col: usize, row: usize) -> Option<MouseBytes> {
    let mut out = MouseBytes::new();
    if mode.contains(TermMode::SGR_MOUSE) {
        out.push_all(b"\x1b[<");
        push_number(&mut out, code as usize);
        out.push(b';');
        push_number(&mut out, col);
        out.push(b';');
        push_number(&mut out, row);
        out.push(if release { b'm' } else { b'M' });
        return Some(out);
    }
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let max = if utf8 { UTF8_MAX_CELL } else { LEGACY_MAX_CELL };
    // Past the limit the position cannot be written; reporting a clamped one
    // would click the wrong cell, so nothing is sent.
    if col > max || row > max {
        return None;
    }
    out.push_all(b"\x1b[M");
    for value in [code as usize, col, row] {
        push_legacy(&mut out, value + 32, utf8);
    }
    Some(out)
}

fn push_legacy(out: &mut MouseBytes, value: usize, utf8: bool) {
    if utf8 && value > 127 {
        out.push((0xC0 | (value >> 6)) as u8);
        out.push((0x80 | (value & 0x3F)) as u8);
    } else {
        out.push(value as u8);
    }
}

fn push_number(out: &mut MouseBytes, n: usize) {
    let mut digits = [0u8; 10];
    let (mut n, mut i) = (n, digits.len());
    loop {
        i -= 1;
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_all(&digits[i..]);
}

/// Wheel on the alternate screen with no mouse mode: arrow keys, so `less`
/// and `man` scroll.
fn alternate_scroll(mode: TermMode, gesture: Gesture) -> Routing {
    let Gesture::Wheel { up } = gesture else {
        return Routing::Local;
    };
    if !mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        return Routing::Local;
    }
    let letter = if up { b'A' } else { b'B' };
    let intro: &[u8] = if mode.contains(TermMode::APP_CURSOR) {
        b"\x1bO"
    } else {
        b"\x1b["
    };
    let mut out = MouseBytes::new();
    for _ in 0..ALT_SCROLL_LINES {
        out.push_all(intro);
        out.push(letter);
    }
    Routing::Send(out)
}

#[cfg(test)]
#[path = "terminal_mouse_tests.rs"]
mod tests;
