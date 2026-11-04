//! The kitty keyboard protocol: what a program asks, the stack that keeps it, what a terminal is told, and a key from a
//! terminal that does not speak it.

use nmux_vt::kitty::{ALL_KEYS, ASSOCIATED_TEXT, DISAMBIGUATE, EVENT_TYPES, How, Op, Stack, encode, op, op_at, tell};
use nmux_vt::{Lexer, ModeState};

/// What the program's bytes do to a screen's stack, token by token.
fn ops(s: &[u8]) -> Vec<Op> {
    let mut out = Vec::new();
    Lexer::new(0).feed(s, |t| out.extend(op(&t)));
    out
}

#[test]
fn pushes_pops_and_sets_are_read_and_nothing_else_is() {
    assert_eq!(
        ops(b"\x1b[>1u\x1b[>u\x1b[<u\x1b[<3u\x1b[<0u\x1b[=5u\x1b[=2;2u\x1b[=1;3u\x1b[>45u"),
        [
            Op::Push(1),
            Op::Push(0),
            Op::Pop(1),
            Op::Pop(3),
            Op::Pop(1),
            Op::Set(5, How::Replace),
            Op::Set(2, How::Add),
            Op::Set(1, How::Remove),
            Op::Push(13), // only the flags there are
        ]
    );
    assert_eq!(ops(b"\x1b[?u\x1b[?1u\x1b[u\x1b[1;2u\x1b[=1;4u\x1b[>1;2u\x1b[>1 u"), []);
    assert_eq!(op_at(b"\x1b[=5;2utail"), Some((Op::Set(5, How::Add), 7)));
    assert_eq!(op_at(b"\x1b[<u"), Some((Op::Pop(1), 4)));
    assert_eq!(op_at(b"\x1b[>1"), None, "not finished");
    assert_eq!(op_at(b"\x1b[?1u"), None);
}

#[test]
fn a_stack_keeps_eight_a_set_changes_the_top_or_makes_one_and_a_pop_past_the_bottom_empties_it() {
    let mut s = Stack::default();
    s.apply(Op::Set(2, How::Add));
    assert_eq!(s.entries(), [2]);
    for f in 1..=9 {
        s.apply(Op::Push(f));
    }
    assert_eq!(s.entries(), [2, 3, 4, 5, 6, 7, 8, 9], "the oldest go");
    s.apply(Op::Set(1, How::Add));
    s.apply(Op::Set(8, How::Remove));
    assert_eq!(s.flags(), 1);
    s.apply(Op::Pop(3));
    assert_eq!(s.flags(), 6);
    s.apply(Op::Pop(100));
    assert_eq!((s.entries(), s.flags()), (&[][..], 0));
}

#[test]
fn each_screen_has_its_own_and_ris_takes_both() {
    let mut m = ModeState::new();
    Lexer::new(0).feed(b"\x1b[>1u\x1b[?1049h", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 0, "the alternate screen's own");
    Lexer::new(0).feed(b"\x1b[>8u", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 8);
    Lexer::new(0).feed(b"\x1b[?1049l", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 1);
    Lexer::new(0).feed(b"\x1b[?1049h", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 8, "kept while away");
    Lexer::new(0).feed(b"\x1bc", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 0);
    Lexer::new(0).feed(b"\x1b[?1049h", |t| m.apply(&t));
    assert_eq!(m.keyboard(), 0);
}

#[test]
fn a_terminal_is_told_with_one_entry_of_nmuxs_own() {
    assert_eq!(tell(0, 0), "");
    assert_eq!(tell(0, 5), "\x1b[>5u");
    assert_eq!(tell(5, 1), "\x1b[=1;1u");
    assert_eq!(tell(1, 1), "");
    assert_eq!(tell(1, 0), "\x1b[<u");
}

fn enc(key: &str, flags: u8) -> String {
    encode(key.as_bytes(), flags).map_or_else(|| "same".to_owned(), |b| String::from_utf8(b).unwrap())
}

#[test]
fn disambiguating_sends_esc_and_keys_with_alt_or_ctrl_as_csi_u_and_leaves_text_alone() {
    let d = DISAMBIGUATE;
    for (key, want) in [
        ("\x1b", "\x1b[27u"),
        ("\x1b\x1b", "\x1b[27;3u"),
        ("\x03", "\x1b[99;5u"),
        ("\x00", "\x1b[32;5u"),
        ("\x08", "\x1b[104;5u"),
        ("\x1c", "\x1b[92;5u"),
        ("\x1bx", "\x1b[120;3u"),
        ("\x1bX", "\x1b[120;4u"),
        ("\x1b\x03", "\x1b[99;7u"),
        ("\x1b\r", "\x1b[13;3u"),
        ("\x1b\x7f", "\x1b[127;3u"),
        ("\x1b ", "\x1b[32;3u"),
        ("\x1bé", "\x1b[233;3u"),
        ("a", "same"),
        ("A", "same"),
        (" ", "same"),
        ("é", "same"),
        ("\r", "same"),
        ("\t", "same"),
        ("\x7f", "same"),
        ("\x1b[A", "same"),
        ("\x1b[1;5C", "same"),
        ("\x1bOP", "same"),
        ("\x1b[3~", "same"),
        ("\x1b[<0;3;4M", "same"),
        ("\x1b[I", "same"),
        ("\x1b]11;rgb:0/0/0\x07", "same"),
    ] {
        assert_eq!(enc(key, d), want, "{key:?}");
    }
    assert_eq!(enc("\x03", EVENT_TYPES), "same", "nothing but releases asked for");
    assert_eq!(enc("\x03", 0), "same");
}

#[test]
fn every_key_sends_text_and_enter_too_with_the_text_when_asked() {
    for (key, want) in
        [("a", "\x1b[97u"), ("A", "\x1b[97;2u"), ("\r", "\x1b[13u"), ("\t", "\x1b[9u"), ("\x7f", "\x1b[127u")]
    {
        assert_eq!(enc(key, ALL_KEYS), want, "{key:?}");
    }
    let t = ALL_KEYS | ASSOCIATED_TEXT;
    assert_eq!(enc("a", t), "\x1b[97;;97u");
    assert_eq!(enc("A", t), "\x1b[97;2;65u");
    assert_eq!(enc("É", t), "\x1b[233;2;201u");
    assert_eq!(enc("\x03", t), "\x1b[99;5u", "a control key types nothing");
    assert_eq!(enc("\x1ba", t), "\x1b[97;3u");
    assert_eq!(enc("\x1b[A", t), "same");
}
