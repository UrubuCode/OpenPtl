use super::*;

const NONE: Modifiers = Modifiers {
    shift: false,
    alt: false,
    control: false,
};

fn sent(r: Routing) -> Vec<u8> {
    match r {
        Routing::Send(b) => b.as_slice().to_vec(),
        other => panic!("expected Send, got {other:?}"),
    }
}

fn sgr() -> TermMode {
    TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE
}

#[test]
fn sgr_press_and_release_are_one_based() {
    let mut e = MouseEncoder::default();
    let p = e.route(sgr(), Gesture::Press(Button::Left), NONE, 0, 0);
    assert_eq!(sent(p), b"\x1b[<0;1;1M");
    let r = e.route(sgr(), Gesture::Release(Button::Right), NONE, 9, 4);
    assert_eq!(sent(r), b"\x1b[<2;10;5m");
    let m = e.route(sgr(), Gesture::Press(Button::Middle), NONE, 300, 99);
    assert_eq!(sent(m), b"\x1b[<1;301;100M");
}

#[test]
fn legacy_encoding_offsets_by_32() {
    let mode = TermMode::MOUSE_REPORT_CLICK;
    let mut e = MouseEncoder::default();
    let p = e.route(mode, Gesture::Press(Button::Left), NONE, 0, 0);
    assert_eq!(sent(p), b"\x1b[M !!");
    // Legacy release carries button 3.
    let r = e.route(mode, Gesture::Release(Button::Left), NONE, 1, 1);
    assert_eq!(sent(r), b"\x1b[M#\"\"");
}

#[test]
fn legacy_cannot_reach_past_column_223() {
    let mode = TermMode::MOUSE_REPORT_CLICK;
    let mut e = MouseEncoder::default();
    // 0-based 222 is 1-based 223: the last one that fits (255 on the wire).
    let ok = e.route(mode, Gesture::Press(Button::Left), NONE, 222, 0);
    assert_eq!(sent(ok), [0x1b, b'[', b'M', 32, 255, 33]);
    let over = e.route(mode, Gesture::Press(Button::Left), NONE, 223, 0);
    assert_eq!(over, Routing::Swallow);
}

#[test]
fn utf8_encoding_reaches_further() {
    let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::UTF8_MOUSE;
    let mut e = MouseEncoder::default();
    // col 1-based 200 + 32 = 232 = 0xC3 0xA8.
    let p = e.route(mode, Gesture::Press(Button::Left), NONE, 199, 0);
    assert_eq!(sent(p), [0x1b, b'[', b'M', 32, 0xC3, 0xA8, 33]);
    let over = e.route(mode, Gesture::Press(Button::Left), NONE, 2015, 0);
    assert_eq!(over, Routing::Swallow);
}

#[test]
fn wheel_is_64_and_65_without_release() {
    let mut e = MouseEncoder::default();
    assert_eq!(
        sent(e.route(sgr(), Gesture::Wheel { up: true }, NONE, 1, 1)),
        b"\x1b[<64;2;2M"
    );
    assert_eq!(
        sent(e.route(sgr(), Gesture::Wheel { up: false }, NONE, 1, 1)),
        b"\x1b[<65;2;2M"
    );
}

#[test]
fn modifiers_combine_into_the_button_byte() {
    let mut e = MouseEncoder::default();
    let m = Modifiers {
        shift: false,
        alt: true,
        control: true,
    };
    let p = e.route(sgr(), Gesture::Press(Button::Right), m, 0, 0);
    assert_eq!(sent(p), b"\x1b[<26;1;1M"); // 2 + 8 + 16
}

#[test]
fn motion_needs_the_right_mode_and_a_new_cell() {
    let drag = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
    let any = TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE;
    let held = Gesture::Move {
        held: Some(Button::Left),
    };
    let free = Gesture::Move { held: None };
    let mut e = MouseEncoder::default();
    assert_eq!(sent(e.route(drag, held, NONE, 2, 3)), b"\x1b[<32;3;4M");
    // Same cell: nothing.
    assert_eq!(e.route(drag, held, NONE, 2, 3), Routing::Swallow);
    // Next cell reports again.
    assert_eq!(sent(e.route(drag, held, NONE, 3, 3)), b"\x1b[<32;4;4M");
    // No button under drag mode: not reported.
    assert_eq!(e.route(drag, free, NONE, 9, 9), Routing::Swallow);
    // Any-motion mode reports it as button 3 + motion bit.
    assert_eq!(sent(e.route(any, free, NONE, 9, 9)), b"\x1b[<35;10;10M");
    // Click-only mode never reports motion.
    assert_eq!(e.route(sgr(), held, NONE, 1, 1), Routing::Swallow);
}

#[test]
fn a_press_in_the_same_cell_as_motion_still_reports() {
    let mode = TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE;
    let mut e = MouseEncoder::default();
    e.route(mode, Gesture::Move { held: None }, NONE, 4, 4);
    let p = e.route(mode, Gesture::Press(Button::Left), NONE, 4, 4);
    assert_eq!(sent(p), b"\x1b[<0;5;5M");
}

#[test]
fn alternate_scroll_sends_arrows_in_both_cursor_modes() {
    let base = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
    let mut e = MouseEncoder::default();
    assert_eq!(
        sent(e.route(base, Gesture::Wheel { up: true }, NONE, 0, 0)),
        b"\x1b[A\x1b[A\x1b[A"
    );
    assert_eq!(
        sent(e.route(base, Gesture::Wheel { up: false }, NONE, 0, 0)),
        b"\x1b[B\x1b[B\x1b[B"
    );
    let app = base | TermMode::APP_CURSOR;
    assert_eq!(
        sent(e.route(app, Gesture::Wheel { up: true }, NONE, 0, 0)),
        b"\x1bOA\x1bOA\x1bOA"
    );
}

#[test]
fn alternate_scroll_needs_alt_screen_and_the_flag() {
    let mut e = MouseEncoder::default();
    let wheel = Gesture::Wheel { up: true };
    assert_eq!(
        e.route(TermMode::ALTERNATE_SCROLL, wheel, NONE, 0, 0),
        Routing::Local
    );
    assert_eq!(
        e.route(TermMode::ALT_SCREEN, wheel, NONE, 0, 0),
        Routing::Local
    );
    // A click is never turned into arrows.
    let both = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
    assert_eq!(
        e.route(both, Gesture::Press(Button::Left), NONE, 0, 0),
        Routing::Local
    );
}

#[test]
fn mouse_mode_wins_over_alternate_scroll() {
    let mode = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL | sgr();
    let mut e = MouseEncoder::default();
    assert_eq!(
        sent(e.route(mode, Gesture::Wheel { up: true }, NONE, 0, 0)),
        b"\x1b[<64;1;1M"
    );
}

#[test]
fn shift_gives_the_gesture_back() {
    let shift = Modifiers {
        shift: true,
        ..NONE
    };
    let mut e = MouseEncoder::default();
    assert_eq!(
        e.route(sgr(), Gesture::Press(Button::Left), shift, 0, 0),
        Routing::Local
    );
    let alt = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
    assert_eq!(
        e.route(alt, Gesture::Wheel { up: true }, shift, 0, 0),
        Routing::Local
    );
}

#[test]
fn nothing_is_sent_without_a_mouse_mode() {
    let mut e = MouseEncoder::default();
    for g in [
        Gesture::Press(Button::Left),
        Gesture::Release(Button::Left),
        Gesture::Move { held: None },
        Gesture::Wheel { up: true },
    ] {
        assert_eq!(e.route(TermMode::SGR_MOUSE, g, NONE, 0, 0), Routing::Local);
    }
}
