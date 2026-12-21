//! Keyboard regressions worth a file of their own.

use super::*;

/// Pressing Ctrl by itself opened the search bar, and the Windows key
/// closed a block. Slint reports a modifier press as a key event whose
/// text sits in the control range, and the `+64` that undoes Slint's
/// Ctrl+letter resolution turned Control into `Q`, Shift into `P`, Alt
/// into `R` and Meta into `W` -- each with its own modifier flag already
/// set, so it matched a real binding.
#[test]
fn a_modifier_alone_is_never_a_shortcut() {
    let bindings = effective(&std::collections::BTreeMap::new());
    for (text, ctrl, shift, alt) in [
        ("\u{10}", false, true, false),  // Shift
        ("\u{11}", true, false, false),  // Control
        ("\u{12}", false, false, true),  // Alt
        ("\u{13}", false, false, true),  // AltGr
        ("\u{14}", false, false, false), // CapsLock
        ("\u{15}", false, true, false),  // right Shift
        ("\u{16}", true, false, false),  // right Control
        ("\u{17}", false, false, false), // Meta
        ("\u{18}", false, false, false), // right Meta
    ] {
        assert!(is_modifier_key(text), "{text:?} is a modifier key");
        for in_terminal in [false, true] {
            assert_eq!(
                resolve(&bindings, in_terminal, text, ctrl, shift, alt),
                None,
                "{text:?} fired a shortcut (in_terminal={in_terminal})"
            );
        }
    }
}

/// The reason the translation exists at all must keep working.
#[test]
fn ctrl_resolved_letters_still_match() {
    assert_eq!(normalize("\u{0e}").as_deref(), Some("N"));
    assert!(!is_modifier_key("\u{0e}"));
}

/// The owner traced his own report: on ABNT2 the `?` is AltGr+W, and he saw
/// the terminal claim it. Whatever shape that key arrives in, nothing may
/// answer to it — a layout character is text, never an action.
#[test]
fn nothing_claims_the_altgr_w_key() {
    let bindings = effective(&std::collections::BTreeMap::new());
    for text in ["?", "w", "W"] {
        for (ctrl, alt, shift) in [
            (false, false, false), // Slint resolved it and cleared both
            (true, true, false),   // Windows' Ctrl+Alt shape
            (false, true, false),  // right Alt reported as plain Alt
        ] {
            for in_terminal in [false, true] {
                let hit = resolve(&bindings, in_terminal, text, ctrl, shift, alt);
                assert_eq!(
                    hit, None,
                    "{text:?} ctrl={ctrl} alt={alt} in_terminal={in_terminal} \
                     is claimed by {hit:?}"
                );
            }
        }
    }
}
