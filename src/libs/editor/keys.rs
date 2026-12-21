//! Slint key events, translated into editor commands.
//!
//! The one table of what the editor claims. A key that maps to `None` is not
//! the editor's: it is left unhandled and goes on to the panel's shortcuts
//! (Ctrl+W, Ctrl+N, Alt+1..9...). A key that maps to a command is accepted here
//! and the panel never sees it, so the table is also the list of what an
//! application shortcut can no longer take while the editor has focus.

use cosmic_text::{Action, Motion};

use crate::libs::shortcuts::{is_modifier_key, tab_digit};

/// What a key asks the editor to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Typing, Enter, Backspace, Delete, Tab.
    Edit(Action),
    /// Moves the cursor; with `extend` the selection grows to follow it.
    Move {
        motion: Motion,
        extend: bool,
    },
    /// Ctrl+Backspace and Ctrl+Delete.
    DeleteWord {
        forward: bool,
    },
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Save,
    /// Escape: drops the selection.
    ClearSelection,
}

/// The private-use block. Slint delivers every non-character key — F1 to F24,
/// Insert, Pause, Menu, the arrows — as a code point in it, so anything that was
/// not recognised as a movement must be dropped here or it is typed into the file
/// as an invisible character.
fn is_private_use(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// Slint's code for the Insert key.
const INSERT: char = '\u{F727}';

/// The letter behind a Ctrl combination.
///
/// With Ctrl held Slint may deliver the letter already resolved as a control
/// character (Ctrl+A as U+0001). The ones that are also a named key — Backspace,
/// Tab, Enter — are not letters here: Ctrl+H, Ctrl+I and Ctrl+M must not erase,
/// indent or break a line, and Ctrl+Backspace has its own meaning.
fn ctrl_letter(first: char) -> Option<char> {
    match first as u32 {
        0x08 | 0x09 | 0x0a | 0x0d | 0x1b => None,
        n @ 0x01..=0x1a => char::from_u32(n + 96),
        _ if first.is_control() || is_private_use(first) => None,
        _ => Some(first.to_ascii_lowercase()),
    }
}

/// Translates a Slint key into an editor command.
pub fn to_command(text: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Command> {
    // A modifier pressed on its own is not a key.
    if is_modifier_key(text) {
        return None;
    }
    let first = text.chars().next()?;

    let motion = match first {
        '\u{F700}' => Some(Motion::Up),
        '\u{F701}' => Some(Motion::Down),
        '\u{F702}' => Some(if ctrl {
            Motion::PreviousWord
        } else {
            Motion::Left
        }),
        '\u{F703}' => Some(if ctrl {
            Motion::NextWord
        } else {
            Motion::Right
        }),
        '\u{F729}' => Some(if ctrl {
            Motion::BufferStart
        } else {
            Motion::Home
        }),
        '\u{F72B}' => Some(if ctrl { Motion::BufferEnd } else { Motion::End }),
        '\u{F72C}' => Some(Motion::PageUp),
        '\u{F72D}' => Some(Motion::PageDown),
        _ => None,
    };
    if let Some(motion) = motion {
        // Ctrl+Up and Ctrl+Down are not the editor's.
        if ctrl && matches!(motion, Motion::Up | Motion::Down) {
            return None;
        }
        return Some(Command::Move {
            motion,
            extend: shift,
        });
    }

    // The Windows clipboard keys: Ctrl+Insert, Shift+Insert, Shift+Delete.
    if first == INSERT {
        return match (ctrl, shift) {
            (true, false) => Some(Command::Copy),
            (false, true) => Some(Command::Paste),
            _ => None,
        };
    }

    // AltGr. Windows reports it as Ctrl+Alt together, with the character already
    // resolved (`@`, `{`, `\` on a Brazilian keyboard). A real Ctrl+Alt+letter
    // stays a shortcut: AltGr never yields an ASCII letter.
    if ctrl && alt {
        return (!first.is_control() && !is_private_use(first) && !first.is_ascii_alphabetic())
            .then_some(Command::Edit(Action::Insert(first)));
    }

    // Alt+1..9 picks a tab on the panel.
    if tab_digit(text, ctrl, shift, alt).is_some() {
        return None;
    }

    if ctrl {
        return match first {
            '\u{0008}' => Some(Command::DeleteWord { forward: false }),
            '\u{007f}' => Some(Command::DeleteWord { forward: true }),
            _ => ctrl_shortcut(ctrl_letter(first)?, shift),
        };
    }

    match first {
        '\u{0008}' => Some(Command::Edit(Action::Backspace)),
        '\u{007f}' if shift => Some(Command::Cut),
        '\u{007f}' => Some(Command::Edit(Action::Delete)),
        '\u{000a}' | '\u{000d}' => Some(Command::Edit(Action::Enter)),
        '\u{0009}' => Some(Command::Edit(if shift {
            Action::Unindent
        } else {
            Action::Indent
        })),
        '\u{001b}' => Some(Command::ClearSelection),
        // F-keys, Insert, Pause, Menu and friends are not text.
        _ if is_private_use(first) || first.is_control() => None,
        _ => Some(Command::Edit(Action::Insert(first))),
    }
}

/// Ctrl plus a letter. Everything not listed belongs to the panel.
fn ctrl_shortcut(letter: char, shift: bool) -> Option<Command> {
    match (letter, shift) {
        ('a', false) => Some(Command::SelectAll),
        ('c', false) => Some(Command::Copy),
        ('x', false) => Some(Command::Cut),
        ('v', false) => Some(Command::Paste),
        ('z', false) => Some(Command::Undo),
        ('z', true) | ('y', false) => Some(Command::Redo),
        ('s', false) => Some(Command::Save),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> Option<Command> {
        to_command(text, false, false, false)
    }

    /// Ctrl held never writes: a Ctrl+S would put a U+0013 into the file.
    #[test]
    fn a_shortcut_never_becomes_text() {
        assert_eq!(to_command("s", true, false, false), Some(Command::Save));
        assert_eq!(to_command("\u{13}", true, false, false), None);
        assert_eq!(key("s"), Some(Command::Edit(Action::Insert('s'))));
        // A Ctrl letter the editor does not claim is left for the panel.
        assert_eq!(to_command("w", true, false, false), None);
        assert_eq!(to_command("\u{17}", true, false, false), None);
        assert_eq!(to_command("n", true, false, false), None);
    }

    #[test]
    fn the_editing_shortcuts() {
        let ctrl = |t: &str, shift: bool| to_command(t, true, false, shift);
        assert_eq!(ctrl("a", false), Some(Command::SelectAll));
        assert_eq!(ctrl("c", false), Some(Command::Copy));
        assert_eq!(ctrl("x", false), Some(Command::Cut));
        assert_eq!(ctrl("v", false), Some(Command::Paste));
        assert_eq!(ctrl("z", false), Some(Command::Undo));
        assert_eq!(ctrl("y", false), Some(Command::Redo));
        assert_eq!(ctrl("z", true), Some(Command::Redo));
        // Slint may send the shifted letter in capitals, or a control character.
        assert_eq!(ctrl("Z", true), Some(Command::Redo));
        assert_eq!(ctrl("\u{01}", false), Some(Command::SelectAll));
        assert_eq!(ctrl("\u{1a}", false), Some(Command::Undo));
        // Ctrl+Shift+C is the terminal's copy, not ours.
        assert_eq!(ctrl("c", true), None);
    }

    /// Ctrl+H, Ctrl+I, Ctrl+M arrive as Backspace, Tab and Enter on some
    /// platforms: with Ctrl held they must not edit.
    #[test]
    fn ctrl_h_i_j_m_do_not_edit() {
        for text in ["\u{08}h", "\u{09}", "\u{0a}", "\u{0d}"] {
            let command = to_command(&text[..1], true, false, false);
            assert!(
                !matches!(
                    command,
                    Some(Command::Edit(_)) | Some(Command::Copy) | Some(Command::Save)
                ),
                "{text:?} -> {command:?}"
            );
        }
        assert_eq!(
            to_command("\u{08}", true, false, false),
            Some(Command::DeleteWord { forward: false })
        );
        assert_eq!(
            to_command("\u{7f}", true, false, false),
            Some(Command::DeleteWord { forward: true })
        );
    }

    #[test]
    fn movement_extends_with_shift() {
        assert_eq!(
            key("\u{F702}"),
            Some(Command::Move {
                motion: Motion::Left,
                extend: false
            })
        );
        assert_eq!(
            to_command("\u{F703}", false, false, true),
            Some(Command::Move {
                motion: Motion::Right,
                extend: true
            })
        );
        assert_eq!(
            to_command("\u{F702}", true, false, true),
            Some(Command::Move {
                motion: Motion::PreviousWord,
                extend: true
            })
        );
        assert_eq!(
            to_command("\u{F729}", true, false, false),
            Some(Command::Move {
                motion: Motion::BufferStart,
                extend: false
            })
        );
        assert_eq!(
            to_command("\u{F72B}", true, false, true),
            Some(Command::Move {
                motion: Motion::BufferEnd,
                extend: true
            })
        );
        assert_eq!(
            key("\u{F729}"),
            Some(Command::Move {
                motion: Motion::Home,
                extend: false
            })
        );
    }

    /// Tab with Shift takes one level off, which is what every editor does.
    #[test]
    fn tab_indents_and_shift_tab_does_the_opposite() {
        assert_eq!(key("\t"), Some(Command::Edit(Action::Indent)));
        assert_eq!(
            to_command("\t", false, false, true),
            Some(Command::Edit(Action::Unindent))
        );
    }

    /// F1 to F24, Insert, Pause and Menu all arrive in U+F704..U+F735: none of
    /// them may reach the file.
    #[test]
    fn function_and_system_keys_write_nothing() {
        for code in 0xF704..=0xF735u32 {
            let text = char::from_u32(code).unwrap().to_string();
            let command = key(&text);
            let known = matches!(code, 0xF729 | 0xF72B | 0xF72C | 0xF72D);
            assert_eq!(command.is_some(), known, "U+{code:04X}");
            if let Some(command) = command {
                assert!(matches!(command, Command::Move { .. }), "U+{code:04X}");
            }
        }
        assert_eq!(to_command("\u{F704}", false, false, true), None);
        assert_eq!(to_command("\u{F727}", false, false, false), None);
        assert_eq!(key("\u{E000}"), None);
    }

    #[test]
    fn insert_is_the_old_clipboard_pair() {
        assert_eq!(
            to_command("\u{F727}", true, false, false),
            Some(Command::Copy)
        );
        assert_eq!(
            to_command("\u{F727}", false, false, true),
            Some(Command::Paste)
        );
        assert_eq!(to_command("\u{7f}", false, false, true), Some(Command::Cut));
    }

    /// A modifier on its own never types or moves.
    #[test]
    fn a_lone_modifier_is_ignored() {
        for code in 0x10..=0x18u32 {
            let text = char::from_u32(code).unwrap().to_string();
            assert_eq!(to_command(&text, true, false, false), None);
        }
    }

    /// AltGr arrives as Ctrl+Alt with the character resolved.
    #[test]
    fn altgr_characters_are_typed() {
        for ch in ['@', '{', '[', '\\', '|', '€'] {
            assert_eq!(
                to_command(&ch.to_string(), true, true, false),
                Some(Command::Edit(Action::Insert(ch))),
                "{ch}"
            );
        }
        assert_eq!(to_command("a", true, true, false), None);
        assert_eq!(to_command("\u{13}", true, true, false), None);
    }

    /// Alt alone resolves a character on some layouts (Alt+W gives `?` on ABNT2):
    /// that character is text. Alt+digit stays the panel's tab picker.
    #[test]
    fn alt_text_is_typed_except_the_tab_digits() {
        assert_eq!(
            to_command("?", false, true, false),
            Some(Command::Edit(Action::Insert('?')))
        );
        assert_eq!(to_command("3", false, true, false), None);
        assert_eq!(key("3"), Some(Command::Edit(Action::Insert('3'))));
    }

    #[test]
    fn escape_clears_the_selection() {
        assert_eq!(key("\u{1b}"), Some(Command::ClearSelection));
    }
}
