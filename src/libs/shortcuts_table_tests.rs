//! The shortcut table itself: defaults, clashes and round-trips.

use super::*;

/// Slint delivers Ctrl+N as U+000E. Without undoing that, the shortcut
/// stored as "N" would never match the key that stored it.
#[test]
fn a_control_character_is_turned_back_into_its_letter() {
    assert_eq!(normalize("\u{e}").as_deref(), Some("N"));
    assert_eq!(normalize("n").as_deref(), Some("N"));
    assert_eq!(normalize("N").as_deref(), Some("N"));
    assert_eq!(normalize(",").as_deref(), Some(","));
}

#[test]
fn a_binding_captured_from_a_control_character_matches_the_plain_letter() {
    let captured = Binding::capture("\u{e}", true, false, false).unwrap();
    assert_eq!(captured.text(), "Ctrl+N");
    assert!(captured.matches("n", true, false, false));
    assert!(captured.matches("\u{e}", true, false, false));
}

/// Without a modifier there is no shortcut: the letter belongs to the text field.
#[test]
fn a_bare_key_is_never_a_shortcut() {
    assert!(Binding::capture("n", false, false, false).is_none());
    assert!(Binding::capture("n", false, true, false).is_none());
    assert!(Binding::capture("n", false, false, true).is_some());
}

#[test]
fn every_shortcut_has_a_distinct_default() {
    let bindings = effective(&BTreeMap::new());
    for (shortcut, binding) in &bindings {
        for (other, other_binding) in &bindings {
            if other != shortcut {
                assert_eq!(
                    clash((*shortcut, binding), (*other, other_binding)),
                    None,
                    "{} clashes with {}",
                    shortcut.id(),
                    other.id()
                );
            }
        }
    }
}

/// The plain form answers on the panel and is left to the shell inside a terminal.
#[test]
fn the_plain_form_answers_on_the_panel_only() {
    let bindings = effective(&BTreeMap::new());
    assert_eq!(
        resolve(&bindings, false, "t", true, false, false),
        Some(Shortcut::NewTab)
    );
    assert_eq!(resolve(&bindings, true, "t", true, false, false), None);
}

/// Inside a terminal the same action answers to Ctrl+Shift+letter.
#[test]
fn the_shift_form_answers_inside_a_terminal() {
    let bindings = effective(&BTreeMap::new());
    assert_eq!(
        resolve(&bindings, true, "T", true, true, false),
        Some(Shortcut::NewTab)
    );
    assert_eq!(resolve(&bindings, false, "T", true, true, false), None);
}

/// Ctrl+C in a terminal interrupts; copying is terminal-only and takes Shift.
#[test]
fn interrupting_the_shell_is_not_stolen_by_copy() {
    let bindings = effective(&BTreeMap::new());
    assert_eq!(resolve(&bindings, true, "c", true, false, false), None);
    assert_eq!(resolve(&bindings, false, "c", true, false, false), None);
    assert_eq!(
        resolve(&bindings, true, "C", true, true, false),
        Some(Shortcut::TerminalCopy)
    );
    assert_eq!(resolve(&bindings, false, "C", true, true, false), None);
}

/// Ctrl+Shift+L inside a terminal is "tidy blocks"; locking is Ctrl+Alt+L
/// and answers to that everywhere.
#[test]
fn locking_does_not_collide_with_the_shift_form_of_tidy() {
    let bindings = effective(&BTreeMap::new());
    assert_eq!(
        resolve(&bindings, true, "L", true, true, false),
        Some(Shortcut::TidyBlocks)
    );
    for in_terminal in [false, true] {
        assert_eq!(
            resolve(&bindings, in_terminal, "l", true, false, true),
            Some(Shortcut::LockVault)
        );
    }
}

/// A custom binding with no Shift form answers as written in both places.
#[test]
fn a_binding_without_a_shift_form_is_the_same_everywhere() {
    let mut custom = BTreeMap::new();
    custom.insert("new-tab".to_string(), Binding::ctrl("5"));
    custom.insert("close-block".to_string(), Binding::ctrl_shift("X"));

    let bindings = effective(&custom);
    for in_terminal in [false, true] {
        assert_eq!(
            resolve(&bindings, in_terminal, "5", true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            resolve(&bindings, in_terminal, "X", true, true, false),
            Some(Shortcut::CloseBlock)
        );
    }
}

#[test]
fn a_custom_binding_replaces_the_default() {
    let mut custom = BTreeMap::new();
    custom.insert("new-tab".to_string(), Binding::ctrl("J"));

    let bindings = effective(&custom);
    assert_eq!(resolve(&bindings, false, "t", true, false, false), None);
    assert_eq!(
        resolve(&bindings, false, "j", true, false, false),
        Some(Shortcut::NewTab)
    );
    assert_eq!(
        resolve(&bindings, true, "J", true, true, false),
        Some(Shortcut::NewTab)
    );
}

#[test]
fn a_binding_that_meets_a_derived_form_is_a_clash() {
    // Ctrl+Shift+T as written is the terminal form of "new tab".
    let taken = Binding::ctrl_shift("T");
    let default = Shortcut::NewTab.default_binding();
    assert_eq!(
        clash((Shortcut::CloseBlock, &taken), (Shortcut::NewTab, &default)),
        Some(true)
    );
}

#[test]
fn alt_digits_pick_a_tab() {
    assert_eq!(tab_digit("1", false, false, true), Some(0));
    assert_eq!(tab_digit("9", false, false, true), Some(8));
    assert_eq!(tab_digit("0", false, false, true), None);
    assert_eq!(tab_digit("1", false, false, false), None);
    assert_eq!(tab_digit("1", true, false, true), None);
}

#[test]
fn every_id_survives_a_round_trip() {
    for shortcut in Shortcut::ALL {
        assert_eq!(Shortcut::parse(shortcut.id()), Some(shortcut));
    }
}
