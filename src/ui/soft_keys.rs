//! What a phone's keyboard typed into a terminal.
//!
//! The terminal is a picture, and no system raises its keyboard over one. The
//! key row (`ui/phone/keys.slint`) keeps a text field out of sight for that,
//! holding a single character nobody sees: with it gone the person pressed
//! backspace, and whatever is there besides it is what they typed. Slint has
//! no way of taking a string apart, so the field hands over the whole text.

use std::sync::Arc;

use slint::ComponentHandle;

use super::{AppWindow, SessionStore};
use crate::backend::Backend;

/// The character the field rests on. Must be the same as `empty` in
/// `ui/phone/keys.slint`.
const SENTINEL: char = '\u{b7}';

/// What happened to the field.
#[derive(Debug, PartialEq)]
enum Change {
    Nothing,
    Backspace,
    Typed(String),
}

fn read(text: &str) -> Change {
    if text.is_empty() {
        return Change::Backspace;
    }
    // Only the first one is ours: the person may type the same character.
    let typed = text.replacen(SENTINEL, "", 1);
    if typed.is_empty() {
        Change::Nothing
    } else {
        Change::Typed(typed)
    }
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    window
        .global::<SessionStore>()
        .on_soft_text(move |session, text, ctrl, alt| {
            if session.is_empty() {
                return;
            }
            let send = |key: &str| {
                super::session_flow::send_key(&backend, &session, key, ctrl, alt, false);
            };
            match read(&text) {
                Change::Nothing => {}
                Change::Backspace => send("\u{8}"),
                // More than a key at once is the keyboard's own clipboard or a
                // word swiped in. With a line break in it, it goes as a paste,
                // so the shell can tell it from the person pressing Enter.
                Change::Typed(typed) if typed.contains('\n') && typed.chars().count() > 1 => {
                    backend.session_paste(&session, super::clipboard::for_shell(&typed));
                }
                Change::Typed(typed) => {
                    for key in typed.chars() {
                        send(key.encode_utf8(&mut [0; 4]));
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_emptied_field_is_a_backspace() {
        assert_eq!(read(""), Change::Backspace);
    }

    #[test]
    fn the_sentinel_alone_is_nothing() {
        assert_eq!(read("\u{b7}"), Change::Nothing);
    }

    #[test]
    fn what_surrounds_the_sentinel_was_typed() {
        assert_eq!(read("\u{b7}ls"), Change::Typed("ls".into()));
        assert_eq!(read("a\u{b7}"), Change::Typed("a".into()));
        // The keyboard replaced everything, sentinel included.
        assert_eq!(read("x"), Change::Typed("x".into()));
    }

    #[test]
    fn typing_the_sentinel_itself_still_types_it() {
        assert_eq!(read("\u{b7}\u{b7}"), Change::Typed("\u{b7}".into()));
    }

    /// Two files hold the same character and nothing else would notice them
    /// drifting apart: every key would then arrive with a stray dot.
    #[test]
    fn the_interface_rests_on_the_same_character() {
        let source = include_str!("../../ui/phone/keys.slint");
        assert!(source.contains(r#"property <string> empty: "\u{b7}";"#));
    }
}
