//! Slint key events, translated into editor actions.

use cosmic_text::{Action, Motion};

use crate::libs::shortcuts::is_modifier_key;

/// The private-use block. Slint delivers every non-character key — F1 to F24,
/// Insert, Pause, Menu, the arrows — as a code point in it, so anything that was
/// not recognised as a movement must be dropped here or it is typed into the file
/// as an invisible character.
fn is_private_use(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// Translates a Slint key into an editor action.
///
/// The codes are the ones the terminal uses (`libs/terminal_keys.rs`); here they
/// become movement instead of bytes.
pub fn to_action(text: &str, ctrl: bool, alt: bool, shift: bool) -> Option<Action> {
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
        '\u{F729}' => Some(Motion::Home),
        '\u{F72B}' => Some(Motion::End),
        '\u{F72C}' => Some(Motion::PageUp),
        '\u{F72D}' => Some(Motion::PageDown),
        _ => None,
    };

    if let Some(motion) = motion {
        return Some(Action::Motion(motion));
    }

    match first {
        // Backspace erases backwards; Delete erases forwards.
        '\u{0008}' => Some(Action::Backspace),
        '\u{007f}' => Some(Action::Delete),
        '\u{000a}' | '\u{000d}' => Some(Action::Enter),
        '\u{0009}' => Some(if shift {
            Action::Unindent
        } else {
            Action::Indent
        }),
        '\u{001b}' => Some(Action::Escape),
        // F-keys, Insert, Pause, Menu and friends are not text.
        _ if is_private_use(first) => None,
        // AltGr. Windows reports it as Ctrl+Alt together, with the character already
        // resolved (`@`, `{`, `\` on a Brazilian keyboard). Dropping it as a Ctrl
        // combination made those characters impossible to type. A real
        // Ctrl+Alt+letter stays a shortcut: AltGr never yields an ASCII letter.
        _ if ctrl && alt && !first.is_control() && !first.is_ascii_alphabetic() => {
            Some(Action::Insert(first))
        }
        // Ctrl held is a shortcut, not text: letting it through would write the control
        // character inside the file.
        _ if ctrl => None,
        _ if first.is_control() => None,
        _ => Some(Action::Insert(first)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl held does not write: without this a Ctrl+S would write a U+0013 into the
    /// file before saving.
    #[test]
    fn a_shortcut_never_becomes_text() {
        assert!(to_action("s", true, false, false).is_none());
        assert!(to_action("\u{13}", true, false, false).is_none());
        assert!(matches!(
            to_action("s", false, false, false),
            Some(Action::Insert('s'))
        ));
    }

    #[test]
    fn the_arrows_move_instead_of_typing() {
        assert!(matches!(
            to_action("\u{F700}", false, false, false),
            Some(Action::Motion(Motion::Up))
        ));
        assert!(matches!(
            to_action("\u{F702}", true, false, false),
            Some(Action::Motion(Motion::PreviousWord))
        ));
    }

    /// Tab with Shift takes one level off, which is what every editor does.
    #[test]
    fn tab_indents_and_shift_tab_does_the_opposite() {
        assert!(matches!(
            to_action("\t", false, false, false),
            Some(Action::Indent)
        ));
        assert!(matches!(
            to_action("\t", false, false, true),
            Some(Action::Unindent)
        ));
    }

    /// F1 to F24, Insert, Pause and Menu all arrive in U+F704..U+F735: none of
    /// them may reach the file.
    #[test]
    fn function_and_system_keys_write_nothing() {
        for code in 0xF704..=0xF735u32 {
            let key = char::from_u32(code).unwrap().to_string();
            // Home, End, PageUp and PageDown live in this range and are movements.
            let moves = matches!(code, 0xF729 | 0xF72B | 0xF72C | 0xF72D);
            let action = to_action(&key, false, false, false);
            assert_eq!(action.is_some(), moves, "U+{code:04X}");
            if let Some(action) = action {
                assert!(matches!(action, Action::Motion(_)), "U+{code:04X}");
            }
        }
        // With a modifier too.
        assert!(to_action("\u{F704}", false, false, true).is_none());
        assert!(to_action("\u{F727}", true, false, false).is_none());
        assert!(to_action("\u{E000}", false, false, false).is_none());
    }

    /// A modifier on its own never types or moves.
    #[test]
    fn a_lone_modifier_is_ignored() {
        for code in 0x10..=0x18u32 {
            let key = char::from_u32(code).unwrap().to_string();
            assert!(to_action(&key, true, false, false).is_none());
        }
    }

    /// AltGr arrives as Ctrl+Alt with the character resolved.
    #[test]
    fn altgr_characters_are_typed() {
        for ch in ['@', '{', '[', '\\', '|', '€'] {
            let key = ch.to_string();
            assert!(
                matches!(to_action(&key, true, true, false), Some(Action::Insert(c)) if c == ch),
                "{ch}"
            );
        }
        // Ctrl+Alt+letter is a shortcut, not AltGr.
        assert!(to_action("a", true, true, false).is_none());
        // A control character is never text, with or without Alt.
        assert!(to_action("\u{13}", true, true, false).is_none());
    }
}
