//! `test/unit/modes.test.js`

use nmux_vt::{Lexer, ModeState};

fn feed(m: &mut ModeState, s: &[u8]) {
    Lexer::new(0).feed(s, |t| m.apply(&t));
}

#[test]
fn power_on_decrqm_answers_match_xterm_js_6() {
    let m = ModeState::new();
    let expected = [
        (1, 2),
        (3, 0),
        (5, 0),
        (6, 2),
        (7, 1),
        (8, 3),
        (9, 2),
        (12, 2),
        (25, 1),
        (45, 2),
        (47, 2),
        (66, 2),
        (67, 4),
        (69, 0),
        (1000, 2),
        (1001, 0),
        (1002, 2),
        (1003, 2),
        (1004, 2),
        (1005, 4),
        (1006, 2),
        (1007, 0),
        (1015, 4),
        (1016, 2),
        (1047, 2),
        (1048, 1),
        (1049, 2),
        (2004, 2),
        (2026, 2),
        (2031, 0),
        (9999, 0),
    ];
    for (mode, state) in expected {
        assert_eq!(m.state(mode), state, "mode {mode}");
    }
}

#[test]
fn set_and_reset_are_tracked_and_raw_is_the_last_explicit_change() {
    let mut m = ModeState::new();
    assert_eq!(m.raw(2026), 0);
    feed(&mut m, b"\x1b[?2026h\x1b[?25l\x1b[?2004;1004h");
    assert_eq!([m.state(2026), m.state(25), m.state(2004), m.state(1004)], [1, 2, 1, 1]);
    assert_eq!([m.raw(2026), m.raw(25)], [1, 2]);
    feed(&mut m, b"\x1b[?2026l");
    assert_eq!([m.state(2026), m.raw(2026)], [2, 2]);
}

#[test]
fn mouse_protocols_and_encodings_are_exclusive_and_any_reset_clears_them() {
    let mut m = ModeState::new();
    feed(&mut m, b"\x1b[?1000h\x1b[?1002h");
    assert_eq!([m.state(1000), m.state(1002)], [2, 1]);
    feed(&mut m, b"\x1b[?1000l");
    assert_eq!(m.state(1002), 2);
    feed(&mut m, b"\x1b[?1006h\x1b[?1016h");
    assert_eq!([m.state(1006), m.state(1016)], [2, 1]);
    feed(&mut m, b"\x1b[?1006l");
    assert_eq!(m.state(1016), 2);
}

#[test]
fn modes_47_1047_and_1049_all_report_whether_the_alternate_screen_is_active() {
    let mut m = ModeState::new();
    feed(&mut m, b"\x1b[?1049h");
    assert_eq!([m.state(47), m.state(1047), m.state(1049)], [1, 1, 1]);
    feed(&mut m, b"\x1b[?47l");
    assert_eq!([m.state(47), m.state(1047), m.state(1049)], [2, 2, 2]);
}

#[test]
fn mode_12_is_always_2_ris_keeps_25_and_decscusr_is_remembered() {
    let mut m = ModeState::new();
    feed(&mut m, b"\x1b[?12h\x1b[?2026h\x1b[?25l\x1b[?2004h\x1bc");
    assert_eq!([m.state(12), m.state(2026), m.state(2004), m.state(25), m.raw(2004)], [2, 2, 2, 2, 0]);
    feed(&mut m, b"\x1b[5 q");
    assert_eq!(m.cursor_style(), Some(5));
}

#[test]
fn the_keypad_follows_deckpam_and_mode_66() {
    let mut m = ModeState::new();
    assert!(!m.keypad());
    feed(&mut m, b"\x1b=");
    assert!(m.keypad());
    feed(&mut m, b"\x1b>");
    assert!(!m.keypad());
    feed(&mut m, b"\x1b[?66h");
    assert!(m.keypad());
    feed(&mut m, b"\x1bc");
    assert!(!m.keypad());
}

#[test]
fn decscusr_with_no_parameter_is_0_and_with_two_reads_the_first() {
    let mut m = ModeState::new();
    feed(&mut m, b"\x1b[ q");
    assert_eq!(m.cursor_style(), Some(0));
    feed(&mut m, b"\x1b[3;4 q");
    assert_eq!(m.cursor_style(), Some(3), "the Node code has NaN here, and writes it into a join");
}
