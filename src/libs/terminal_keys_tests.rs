use super::*;
use crate::libs::shortcuts;

const PLAIN: KeyMode = KeyMode {
    app_cursor: false,
    alt_screen: false,
    option_composes: false,
};
const APP: KeyMode = KeyMode {
    app_cursor: true,
    ..PLAIN
};
const FULLSCREEN: KeyMode = KeyMode {
    alt_screen: true,
    ..PLAIN
};

fn key(text: &str, ctrl: bool, alt: bool, shift: bool) -> Vec<u8> {
    encode(text, ctrl, alt, shift, PLAIN)
}

fn ctrl(text: &str) -> Vec<u8> {
    key(text, true, false, false)
}

#[test]
fn plain_text_passes_through() {
    assert_eq!(key("a", false, false, false), b"a");
    assert_eq!(key("ç", false, false, false), "ç".as_bytes());
}

/// The arrows become an ANSI sequence, not Slint's private code point.
///
/// Sending `U+F700` raw was what made the shell show `?` and not walk through
/// the history.
#[test]
fn arrows_become_ansi_sequences() {
    assert_eq!(key("\u{F700}", false, false, false), b"\x1b[A");
    assert_eq!(key("\u{F701}", false, false, false), b"\x1b[B");
    assert_eq!(key("\u{F703}", false, false, false), b"\x1b[C");
    assert_eq!(key("\u{F702}", false, false, false), b"\x1b[D");
}

/// `Keyboard.ts:126-128`, `139-141`, `152-154`, `165-167`, `191-193`, `201-203`.
#[test]
fn application_cursor_mode_uses_ss3() {
    let send = |text| encode(text, false, false, false, APP);
    assert_eq!(send("\u{F700}"), b"\x1bOA");
    assert_eq!(send("\u{F701}"), b"\x1bOB");
    assert_eq!(send("\u{F703}"), b"\x1bOC");
    assert_eq!(send("\u{F702}"), b"\x1bOD");
    assert_eq!(send("\u{F729}"), b"\x1bOH");
    assert_eq!(send("\u{F72B}"), b"\x1bOF");
}

/// Only the bare key changes form; a modified one is `CSI 1 ; m x` either way
/// (`Keyboard.ts:124-125`: the modifier test comes first).
#[test]
fn application_cursor_mode_leaves_modified_keys_alone() {
    assert_eq!(encode("\u{F700}", true, false, false, APP), b"\x1b[1;5A");
    // Tilde and F-keys are not cursor keys.
    assert_eq!(encode("\u{F72C}", false, false, false, APP), b"\x1b[5~");
    assert_eq!(encode("\u{F704}", false, false, false, APP), b"\x1bOP");
}

/// A Ctrl+C that ALREADY arrived resolved must not be transformed again.
///
/// It was the garbage-on-screen defect: "letter minus 64" on a `U+0003` gives
/// 195, which starts a UTF-8 sequence and comes out as two replacement
/// characters.
#[test]
fn an_already_resolved_control_char_is_not_touched() {
    assert_eq!(ctrl("\u{3}"), vec![3]);
    assert_eq!(ctrl("\u{1}"), vec![1]);
}

/// Ctrl+letter that arrived as a letter becomes the control code.
#[test]
fn ctrl_with_a_letter_becomes_a_control_code() {
    assert_eq!(ctrl("c"), vec![3]);
    assert_eq!(ctrl("C"), vec![3]);
    assert_eq!(ctrl("a"), vec![1]);
    assert_eq!(ctrl("d"), vec![4]);
    assert_eq!(ctrl("z"), vec![26]);
}

/// `Keyboard.ts:317-331` and `371-373`.
#[test]
fn ctrl_with_punctuation_and_digits_follows_xterm() {
    assert_eq!(ctrl(" "), vec![0]);
    assert_eq!(ctrl("@"), vec![0]);
    assert_eq!(ctrl("["), vec![27]);
    assert_eq!(ctrl("\\"), vec![28]);
    assert_eq!(ctrl("]"), vec![29]);
    assert_eq!(ctrl("^"), vec![30]);
    assert_eq!(ctrl("_"), vec![31]);
    assert_eq!(ctrl("/"), vec![31]);
    for (digit, code) in [("3", 27), ("4", 28), ("5", 29), ("6", 30), ("7", 31)] {
        assert_eq!(ctrl(digit), vec![code], "Ctrl+{digit}");
    }
    assert_eq!(ctrl("8"), vec![0x7f]);
    // Not in xterm.js (it has the Shift form only), traditional xterm.
    assert_eq!(ctrl("2"), vec![0]);
    // Digits with no meaning under Ctrl keep arriving as text.
    assert_eq!(ctrl("1"), b"1");
}

/// A new Ctrl sequence is useless if a shortcut takes the key first. Inside
/// a terminal `send_key` asks `shortcuts::resolve(.., true, ..)` before
/// encoding; none of the ones above may be a factory shortcut.
#[test]
fn the_new_ctrl_sequences_collide_with_no_default_shortcut() {
    let table = shortcuts::effective(&Default::default());
    for text in [
        "2", "3", "4", "5", "6", "7", "8", "/", "[", "\\", "]", "^", "_", "@", " ",
    ] {
        for shift in [false, true] {
            assert_eq!(
                shortcuts::resolve(&table, true, text, true, shift, false),
                None,
                "Ctrl+{text} (shift {shift}) is taken by a shortcut"
            );
        }
    }
}

/// Alt puts ESC in front.
#[test]
fn alt_prefixes_escape() {
    assert_eq!(key("b", false, true, false), vec![0x1b, b'b']);
    assert_eq!(key("B", false, true, true), vec![0x1b, b'B']);
    assert_eq!(key("\u{F702}", false, true, true), b"\x1b[1;4D");
    // `Keyboard.ts:87-89`, `107`, `114-116`.
    assert_eq!(key("\u{8}", false, true, false), vec![0x1b, 0x7f]);
    assert_eq!(key("\n", false, true, false), vec![0x1b, b'\r']);
    assert_eq!(key("\u{1b}", false, true, false), vec![0x1b, 0x1b]);
    // `Keyboard.ts:347`.
    assert_eq!(key(" ", false, true, false), vec![0x1b, b' ']);
    assert_eq!(key(" ", true, true, false), vec![0x1b, 0]);
}

/// Ctrl+Alt+letter is a chord (`Keyboard.ts:340`: ESC then the control code).
#[test]
fn a_real_ctrl_alt_letter_is_still_a_combination() {
    assert_eq!(key("c", true, true, false), vec![0x1b, 3]);
    assert_eq!(key("t", true, true, false), vec![0x1b, 20]);
    assert_eq!(key("T", true, true, true), vec![0x1b, 20]);
}

/// Backspace sends DEL: BS erases nothing in many shells.
#[test]
fn backspace_sends_del() {
    assert_eq!(key("\u{0008}", false, false, false), vec![0x7f]);
}

#[test]
fn enter_and_tab_send_what_the_shell_expects() {
    assert_eq!(key("\u{000a}", false, false, false), b"\r");
    assert_eq!(key("\u{0009}", false, false, false), b"\t");
    assert_eq!(key("\u{0019}", false, false, true), b"\x1b[Z");
}

#[test]
fn function_keys_are_mapped() {
    assert_eq!(key("\u{F704}", false, false, false), b"\x1bOP");
    assert_eq!(key("\u{F70F}", false, false, false), b"\x1b[24~");
    // Beyond F12 nothing is sent: no reference for the numbers.
    assert!(key("\u{F710}", false, false, false).is_empty());
}

/// A key without text sends nothing: a lone modifier is not input.
#[test]
fn an_empty_key_sends_nothing() {
    assert!(key("", false, false, false).is_empty());
    assert!(key("", true, true, false).is_empty());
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

/// In vim `ESC b` is Escape and then `b`: on the alternate screen the keys
/// keep the xterm.js forms (`Keyboard.ts:86`, `124-125`, `181-182`).
#[test]
fn the_readline_word_keys_step_aside_on_the_alternate_screen() {
    let send = |text, c, a| encode(text, c, a, false, FULLSCREEN);
    assert_eq!(send("\u{F702}", false, true), b"\x1b[1;3D");
    assert_eq!(send("\u{F703}", false, true), b"\x1b[1;3C");
    assert_eq!(send("\u{7f}", true, false), b"\x1b[3;5~");
    assert_eq!(send("\u{8}", true, false), b"\x08");
}

/// Unmodified keys keep their short forms.
#[test]
fn unmodified_special_keys_keep_the_short_forms() {
    assert_eq!(key("\u{F729}", false, false, false), b"\x1b[H");
    assert_eq!(key("\u{7f}", false, false, false), b"\x1b[3~");
    assert_eq!(key("\u{F72C}", false, false, false), b"\x1b[5~");
}

/// AltGr that a backend still reports as Ctrl+Alt: the character it made
/// passes untouched. On Windows Slint clears the modifiers itself, so this is
/// the net under it.
#[test]
fn altgr_characters_are_not_control_combinations() {
    assert_eq!(key("@", true, true, false), b"@");
    assert_eq!(key("/", true, true, false), b"/");
    assert_eq!(key("?", true, true, false), b"?");
    assert_eq!(key("€", true, true, false), "€".as_bytes());
    assert_eq!(key("[", true, true, false), b"[");
    // Non-ASCII layout characters that happen to be letters.
    assert_eq!(key("ą", true, true, false), "ą".as_bytes());
    assert_eq!(key("ß", true, true, false), "ß".as_bytes());
}

/// AltGr that Slint already resolved (the usual case): no modifiers at all.
#[test]
fn a_resolved_layout_character_is_plain_text() {
    assert_eq!(key("?", false, false, false), b"?");
    assert_eq!(key("/", false, false, false), b"/");
    assert_eq!(key("°", false, false, false), "°".as_bytes());
    // And a stray Ctrl on top of an AltGr character is not a control code.
    assert_eq!(key("?", true, false, false), b"?");
}

/// A composed accent typed directly is plain UTF-8, and so is what a dead key
/// produces once the system composed it.
#[test]
fn composed_accents_pass_through() {
    assert_eq!(key("ã", false, false, false), "ã".as_bytes());
    assert_eq!(key("á", false, false, false), "á".as_bytes());
    assert_eq!(key("ç", false, false, true), "ç".as_bytes());
}

/// `Keyboard.ts:333-334`: on macOS Option is a third level, not Meta.
#[test]
fn macos_option_composes_instead_of_prefixing_escape() {
    let mac = KeyMode {
        option_composes: true,
        ..PLAIN
    };
    assert_eq!(encode("∑", false, true, false, mac), "∑".as_bytes());
    // An ASCII result is still Meta.
    assert_eq!(encode("b", false, true, false, mac), vec![0x1b, b'b']);
}

#[test]
fn local_keys_are_not_sent() {
    let act = |text, c, a, s, m| local_action(text, c, a, s, m);
    assert_eq!(
        act("\u{F727}", false, false, true, PLAIN),
        Some(LocalAction::Paste)
    );
    assert_eq!(
        act("\u{F727}", true, false, false, PLAIN),
        Some(LocalAction::Copy)
    );
    assert_eq!(act("\u{F727}", false, false, false, PLAIN), None);
    assert_eq!(
        act("\u{F72C}", false, false, true, PLAIN),
        Some(LocalAction::ScrollPage { up: true })
    );
    assert_eq!(
        act("\u{F72D}", false, false, true, PLAIN),
        Some(LocalAction::ScrollPage { up: false })
    );
    // No history on the alternate screen: the program gets the key.
    assert_eq!(act("\u{F72C}", false, false, true, FULLSCREEN), None);
    assert_eq!(act("\u{F72C}", false, false, false, PLAIN), None);
}

/// The owner's case, in the one shape that was broken: the right Alt reported
/// as a plain Alt, carrying the character the layout made.
///
/// `?` is AltGr+W on ABNT2. It was going out as `ESC ?`, which readline reads
/// as possible-completions, so the character could not be typed at all.
#[test]
fn a_layout_character_with_alt_is_text_not_meta() {
    for ch in ["?", "/", "[", "]", "{", "}", "\\", "°", "¹", "£", "¬", "ã"] {
        assert_eq!(
            key(ch, false, true, false),
            ch.as_bytes(),
            "{ch:?} with Alt must be the character"
        );
        // And with Ctrl too, which is how Windows spells AltGr.
        assert_eq!(
            key(ch, true, true, false),
            ch.as_bytes(),
            "{ch:?} with Ctrl+Alt must be the character"
        );
    }
}

/// The cost of the rule above, pinned so nobody undoes it by accident: Meta
/// still works for letters and digits, which is what `Alt+b` and `Alt+f` need.
#[test]
fn alt_still_means_meta_for_letters_and_digits() {
    assert_eq!(key("b", false, true, false), b"\x1bb");
    assert_eq!(key("f", false, true, false), b"\x1bf");
    assert_eq!(key("7", false, true, false), b"\x1b7");
}
