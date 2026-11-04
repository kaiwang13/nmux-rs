//! `test/unit/responder.test.js`. The waits for cursor reports are the holder's timers, so the tests of their timing are
//! in `holder.rs`; here the responder is given its answers directly.

use nmux_holder::{Colors, Cpr, Forward, Responder};
use nmux_vt::{Lexer, ModeState};

struct Setup {
    modes: ModeState,
    lexer: Lexer,
    r: Responder,
    writes: Vec<String>,
    forwards: Vec<Forward>,
}

impl Setup {
    fn new(colors: Option<Colors>) -> Self {
        Self {
            modes: ModeState::new(),
            lexer: Lexer::new(0),
            r: Responder::new(colors),
            writes: Vec::new(),
            forwards: Vec::new(),
        }
    }

    fn feed(&mut self, s: &str) {
        let bytes: Vec<u8> = s.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect();
        let Self { modes, lexer, r, writes, forwards } = self;
        lexer.feed(&bytes, |t| {
            modes.apply(&t);
            forwards.extend(r.on_token(&t, modes));
            if let Some(b) = r.drain() {
                writes.push(b.iter().map(|&b| char::from(b)).collect());
            }
        });
    }

    fn resolve(&mut self, entry: u64, bytes: Option<&[u8]>) {
        self.r.resolve(entry, bytes.map(<[u8]>::to_vec));
        if let Some(b) = self.r.drain() {
            self.writes.push(b.iter().map(|&b| char::from(b)).collect());
        }
    }
}

fn colors() -> Colors {
    Colors { fg: Some("rgb:c5c5/c8c8/c6c6".into()), bg: Some("rgb:1e1e/2222/2727".into()) }
}

#[test]
fn answers_xtversion_da1_decrqm_da2_and_dsr_5_in_stream_order() {
    let mut s = Setup::new(None);
    s.feed("\x1b[>0q\x1b[c\x1b[?2026$p\x1b[>c\x1b[5n\x1b[0c");
    assert_eq!(
        s.writes.concat(),
        "\x1bP>|xterm.js(6.0.0)\x1b\\\x1b[?1;2c\x1b[?2026;2$y\x1b[>0;276;0c\x1b[0n\x1b[?1;2c"
    );
}

#[test]
fn decrqm_reflects_a_mode_set_earlier_in_the_same_chunk() {
    let mut s = Setup::new(None);
    s.feed("\x1b[?2026h\x1b[?2026$p");
    assert_eq!(s.writes.concat(), "\x1b[?2026;1$y");
}

#[test]
fn decrqm_reads_the_number_as_parse_int_does() {
    let mut s = Setup::new(None);
    s.feed("\x1b[?0025$p\x1b[?$p\x1b[?99999999999$p");
    assert_eq!(s.writes.concat(), "\x1b[?25;1$y\x1b[?99999999999;0$y", "no number, no answer");
}

#[test]
fn unanswered_queries_osc_11_window_ops_and_xtgettcap() {
    let mut s = Setup::new(None);
    s.feed("\x1b]11;?\x07\x1b[18t\x1bP+q544e\x1b\\");
    assert!(s.writes.is_empty() && s.forwards.is_empty());
}

#[test]
fn the_kitty_keyboard_flags_are_answered_as_the_program_set_them_on_the_screen_it_is_on() {
    let mut s = Setup::new(None);
    s.feed("\x1b[?u\x1b[>1u\x1b[?u\x1b[=4;2u\x1b[?u\x1b[?1049h\x1b[?u\x1b[?1049l\x1b[<u\x1b[?u");
    assert_eq!(s.writes.concat(), "\x1b[?0u\x1b[?1u\x1b[?5u\x1b[?0u\x1b[?0u");
}

#[test]
fn a_cpr_blocks_later_answers_until_the_server_replies() {
    let mut s = Setup::new(None);
    s.feed("\x1b[6n\x1b[c");
    assert_eq!(s.forwards, [Forward { entry: s.forwards[0].entry, kind: Cpr::Cpr, offset: 4 }]);
    assert_eq!(s.writes, Vec::<String>::new());
    let entry = s.forwards[0].entry;
    s.resolve(entry, Some(b"\x1b[3;7R"));
    assert_eq!(s.writes.concat(), "\x1b[3;7R\x1b[?1;2c");
}

#[test]
fn a_cpr_answered_with_nothing_lets_the_rest_go_and_only_the_first_word_counts() {
    let mut s = Setup::new(None);
    s.feed("\x1b[?6n\x1b[c");
    assert_eq!(s.forwards[0].kind, Cpr::Decxcpr);
    let entry = s.forwards[0].entry;
    s.resolve(entry, None);
    s.resolve(entry, Some(b"late"));
    assert_eq!(s.writes.concat(), "\x1b[?1;2c");
    assert_eq!(s.r.waiting(), 0);
}

#[test]
fn osc_10_and_11_are_answered_from_the_recorded_colours_in_order_and_osc_12_never() {
    let mut s = Setup::new(Some(colors()));
    s.feed("\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07");
    assert_eq!(s.writes.concat(), "\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\\x1b]11;rgb:1e1e/2222/2727\x1b\\");
}

#[test]
fn osc_10_or_11_alone_is_answered_on_its_own() {
    let mut s = Setup::new(Some(colors()));
    s.feed("\x1b]10;?\x07");
    assert_eq!(s.writes.concat(), "\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\");
    let mut s = Setup::new(Some(colors()));
    s.feed("\x1b]11;?\x07");
    assert_eq!(s.writes.concat(), "\x1b]11;rgb:1e1e/2222/2727\x1b\\");
}

#[test]
fn no_colours_leave_osc_10_and_11_unanswered() {
    let mut s = Setup::new(None);
    s.feed("\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07");
    assert_eq!(s.writes, Vec::<String>::new());
}

#[test]
fn a_malformed_recorded_colour_is_never_written_into_the_pty() {
    let bads = [
        "rgb:x",
        "#1e1e2227",
        "rgba:1e1e/2222/2727/ffff",
        "",
        "rgb:1e1e/2222",
        "rgb:1e1e/2222/2727\x1b",
        "rgb:1e1e/2222/2727\x1b\\extra",
    ];
    for bad in bads {
        let mut s = Setup::new(Some(Colors { fg: Some(bad.into()), bg: None }));
        s.feed("\x1b]10;?\x07");
        assert!(s.writes.is_empty(), "fg={bad:?}");
        let mut s = Setup::new(Some(Colors { fg: None, bg: Some(bad.into()) }));
        s.feed("\x1b]11;?\x07");
        assert!(s.writes.is_empty(), "bg={bad:?}");
    }
}
