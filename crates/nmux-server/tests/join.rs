//! `test/unit/snapshot.test.js` and `test/unit/tracking.test.js`: joins, written into a terminal of nmux-term's, which is
//! xterm's equal, and read back.

mod common;

use common::Fed;
use nmux_server::output::{Client, Emulator, Join, Tracker, join_bytes, join_geometry, mode_bytes};
use nmux_term::{MouseEncoding, MouseProtocol, Terminal};
use nmux_vt::{Lexer, ModeState};

fn reset(n: usize) -> String {
    format!("\x1b[H{}\x1b[H", "\x1b[2K\x1b[1B".repeat(n))
}

#[allow(clippy::unnecessary_wraps)] // the shape of a banner, which may say nothing
fn banner(n: usize) -> Option<String> {
    Some(format!("── nmux · demo · {n} lines of history ──"))
}

/// Lines `{prefix}{i}`, each ending with CR LF.
fn numbered(range: std::ops::RangeInclusive<usize>, prefix: &str) -> String {
    range.map(|i| format!("{prefix}{i}\r\n")).collect::<Vec<_>>().concat()
}

/// Every line of a buffer.
fn lines(b: &nmux_term::BufferView<'_>) -> Vec<String> {
    (0..b.len()).map(|y| b.line_text(y, true, 0, None).unwrap_or_default()).collect()
}

fn join_with(
    emulator: &Emulator,
    tracker: &Tracker,
    client: Client,
    limit: Option<usize>,
    banner: impl FnMut(usize) -> Option<String>,
) -> Vec<u8> {
    join_bytes(Join { emulator, tracker, banner, client, history_limit: limit, history_from: 0 })
}

fn session(pty_rows: u32, script: &str) -> Fed {
    let mut s = Fed::fixed(pty_rows, 10_000, false);
    s.feed(script);
    if let Some(c) = s.pipeline.flush(&mut s.tracker, nmux_io::Time::ZERO) {
        s.give(&c);
    }
    s
}

// ---- snapshot.test.js ----------------------------------------------------------------------------------------------

#[test]
fn a_join_scrolls_the_shell_away_then_banner_history_and_the_screen_at_the_bottom() {
    // 30 lines scroll through a 10-row pty; the reset then erases the 9 still on screen, so 21 are history
    let mut script = numbered(1..=30, "history ");
    script += &reset(10);
    script += &numbered(1..=9, "screen ");
    script += "❯ draft";
    let s = session(10, &script);
    let mut client = Terminal::new(80, 16, 1000);
    client.write(b"shell line 1\r\nshell line 2\r\n$ nmux attach");
    let client_info = Client { rows: 16, cols: 80, cursor_row: Some(3), ..Client::default() };
    let bytes = join_with(&s.emulator, &s.tracker, client_info, None, banner);
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("\x1b[2J"), "never ED2");
    assert!(!text.contains("\x1bc"), "never RIS");
    client.write(&bytes);
    let all = lines(&client.normal());
    let sep = all.iter().position(|l| l.starts_with("── nmux · demo · 21 lines of history ──")).unwrap();
    assert!(sep > 0 && all[..sep].iter().any(|l| l == "shell line 1"), "the shell stays above, in the scrollback");
    let b = client.active();
    let viewport = &all[b.base_y()..];
    assert_eq!(viewport[6], "screen 1", "the screen's first row lands on the client's row Δc + 1 = 7");
    assert_eq!(viewport[15], "❯ draft");
    assert_eq!((b.cursor_y(), b.cursor_x()), (15, 7));
    let history: Vec<String> = (1..=21).map(|i| format!("history {i}")).collect();
    assert_eq!(all[sep + 1..sep + 22], history[..]);
}

#[test]
fn the_history_limit_caps_the_history_and_the_geometry_counts_it() {
    let script = numbered(1..=50, "h");
    let s = session(10, &format!("{script}{}x", reset(10)));
    let g = join_geometry(&s.emulator, &s.tracker, Some(5), 0);
    assert_eq!(g.scr - g.h0, 5);
    let mut client = Terminal::new(80, 10, 1000);
    client.write(&join_with(
        &s.emulator,
        &s.tracker,
        Client { rows: 10, cols: 80, cursor_row: Some(1), ..Client::default() },
        Some(5),
        banner,
    ));
    assert!(lines(&client.normal()).iter().any(|l| l.contains("5 lines of history")));
}

#[test]
fn the_alternate_screen_is_entered_where_1049_saved_the_cursor_and_drawn_from_the_top() {
    // ?1049h saves the normal cursor itself, at "more", column 4, over the earlier ESC 7
    let s = session(10, "normal text\x1b7\r\nmore\x1b[?1049h\x1b[2;3Hvim here\x1b[4;1H");
    let mut client = Terminal::new(80, 10, 1000);
    client.write(&join_with(
        &s.emulator,
        &s.tracker,
        Client { rows: 10, cols: 80, cursor_row: Some(1), ..Client::default() },
        None,
        banner,
    ));
    assert!(client.alternate_active());
    assert_eq!(client.alternate().line_text(1, true, 0, None).unwrap(), "  vim here");
    assert_eq!((client.active().cursor_y(), client.active().cursor_x()), (3, 0));
    client.write(b"\x1b[?1049l");
    let n = client.normal();
    assert_eq!(
        n.line_text(n.base_y() + n.cursor_y(), true, 0, None).unwrap(),
        "more",
        "?1049l puts back what ?1049h saved"
    );
    assert_eq!(n.cursor_x(), 4);
}

#[test]
fn the_join_ends_with_the_modes_the_title_the_pen_and_the_cursor_visibility() {
    let s = session(10, "\x1b]0;✳ t\x07\x1b[?2004h\x1b[?1004h\x1b[?25l\x1b[1;38;5;9m");
    let bytes = join_with(
        &s.emulator,
        &s.tracker,
        Client { rows: 10, cols: 80, cursor_row: Some(1), ..Client::default() },
        None,
        banner,
    );
    let text = String::from_utf8(bytes).unwrap();
    assert!(
        text.ends_with("\x1b[?2004h\x1b[?1004h\x1b]0;✳ t\x07\x1b[0m\x1b[1;38;5;9m\x1b[?25l"),
        "{:?}",
        &text[text.len() - 80..]
    );
}

#[test]
fn a_join_leaves_the_mouse_on_however_a_program_got_there() {
    for stream in
        ["\x1b[?1002l\x1b[?1000h\x1b[?1016l\x1b[?1006h", "\x1b[?1002h\x1b[?1000h\x1b[?1006h", "\x1b[?1000h\x1b[?1006h"]
    {
        let mut m = ModeState::new();
        Lexer::new(0).feed(stream.as_bytes(), |t| m.apply(&t));
        for every in [false, true] {
            let mut term = Terminal::new(80, 24, 100);
            term.write(mode_bytes(&m, &[2004, 1004, 9, 1000, 1002, 1003, 1006, 1016], every).as_bytes());
            assert_eq!(term.modes().mouse_protocol, MouseProtocol::Vt200, "{stream:?} every={every}");
            assert_eq!(term.modes().mouse_encoding, MouseEncoding::Sgr, "{stream:?} every={every}");
        }
    }
}

// ---- tracking.test.js ----------------------------------------------------------------------------------------------

fn open(cols: u32, rows: u32) -> Fed {
    Fed::tracking(cols, rows, 10_000, false)
}

/// Joins a fresh terminal of this size, and returns it and the bytes.
fn join(s: &Fed, cols: usize, rows: usize) -> (Terminal, Vec<u8>) {
    join_in(s, Terminal::new(cols, rows, 1000), Client { rows, cols, cursor_row: Some(1), ..Client::default() }, None)
}

fn join_in(s: &Fed, mut term: Terminal, client: Client, limit: Option<usize>) -> (Terminal, Vec<u8>) {
    let bytes = join_with(&s.emulator, &s.tracker, client, limit, |_| None);
    term.write(&bytes);
    (term, bytes)
}

fn contains(bytes: &[u8], what: &str) -> bool {
    String::from_utf8_lossy(bytes).contains(what)
}

#[test]
fn nothing_is_held_back_a_home_is_passed_on_at_once() {
    let mut s = open(40, 10);
    let chunks = s.pipeline.process(&mut s.tracker, 0, b"\x1b[H", nmux_io::Time::ZERO);
    assert_eq!(chunks.len(), 1);
    assert!(matches!(chunks[0].edits[0].kind, nmux_server::output::EditKind::Row { .. }));
    assert!(s.pipeline.quiescent());
}

#[test]
fn a_resize_reaches_the_emulator_at_its_offset_also_when_nothing_follows_it() {
    let mut s = open(40, 10);
    s.feed("before");
    assert_eq!(s.emulator.cols(), 40);
    s.resize(60, 20);
    assert_eq!((s.emulator.cols(), s.emulator.rows()), (60, 20));
    s.feed(&format!("\r\n{}", "x".repeat(50)));
    let shown: Vec<String> = lines(&s.emulator.term().active()).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(shown, ["before".to_owned(), "x".repeat(50)], "it wraps at the new width");
}

#[test]
fn a_resize_in_the_middle_of_a_batch_lands_between_the_bytes_around_it() {
    let mut s = open(10, 10);
    let a = s.pipeline.process(&mut s.tracker, 0, "a".repeat(15).as_bytes(), nmux_io::Time::ZERO);
    s.tracker.note_resize(20, 10, 15);
    let b = s.pipeline.process(&mut s.tracker, 15, "b".repeat(15).as_bytes(), nmux_io::Time::ZERO);
    for c in a.iter().chain(&b) {
        s.give(c);
    }
    let shown: String = lines(&s.emulator.term().active()).concat();
    assert_eq!(shown.replace('a', "").len(), 15);
    assert_eq!(s.emulator.cols(), 20);
}

#[test]
fn a_line_longer_than_the_terminal_stays_one_line_in_the_terminal_it_joins() {
    let mut s = open(20, 5);
    s.feed(&format!("{}\r\n$ ", "a".repeat(50)));
    let (mut term, bytes) = join(&s, 20, 5);
    assert!(!contains(&bytes, "\x1b[2J"), "never ED2");
    assert_eq!(term.active().is_wrapped(term.active().base_y() + 1), Some(true));
    term.resize(60, 5);
    assert!(lines(&term.normal()).contains(&"a".repeat(50)), "the terminal sees one line it can reflow");
}

#[test]
fn a_line_that_crosses_from_history_into_the_screen_is_not_broken_where_it_crosses() {
    let mut s = open(10, 3);
    s.feed(&"b".repeat(45));
    let (term, _) = join(&s, 10, 3);
    let b = term.normal();
    for i in 1..5 {
        assert_eq!(b.is_wrapped(b.len() - i), Some(true), "row {i} from the bottom");
    }
    assert_eq!(term.active().cursor_x(), 5);
}

#[test]
fn a_cursor_waiting_to_wrap_is_still_waiting_after_a_join() {
    let mut s = open(10, 4);
    s.feed("0123456789");
    let (mut term, _) = join(&s, 10, 4);
    term.write(b"X");
    let shown: Vec<String> = lines(&term.active()).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(shown[shown.len() - 2..], ["0123456789".to_owned(), "X".to_owned()], "the next character wraps");
}

#[test]
fn a_pending_wrap_with_a_coloured_last_cell_keeps_its_colour() {
    let mut s = open(4, 3);
    s.feed("abc\x1b[31md\x1b[0m");
    let (term, _) = join(&s, 4, 3);
    let mut line = nmux_term::LineBuf::new();
    assert!(term.active().read_line(term.active().base_y(), &mut line));
    let mut chars = String::new();
    line.chars(3, &mut chars);
    assert_eq!(chars, "d");
    let mut key = String::new();
    nmux_term::cells::attr_key(line.cell(3).attr, &mut key);
    assert_eq!(key, "31");
}

#[test]
fn every_mode_a_program_set_is_restored_including_those_that_change_the_arrow_keys() {
    let mut s = open(40, 10);
    s.feed("\x1b[?1h\x1b=\x1b[?2004h\x1b[?1000h\x1b[?1006h");
    let (term, _) = join(&s, 40, 10);
    let m = term.modes();
    assert_eq!(
        (m.application_cursor_keys, m.application_keypad, m.bracketed_paste, m.mouse_protocol),
        (true, true, true, MouseProtocol::Vt200)
    );
}

#[test]
fn scroll_margins_survive_a_join_moved_down_for_a_taller_client() {
    let mut s = open(40, 10);
    s.feed("\x1b[2;5r\x1b[3;7H");
    let (same, bytes) = join(&s, 40, 10);
    assert_eq!((same.active().cursor_y(), same.active().cursor_x()), (2, 6));
    assert!(contains(&bytes, "\x1b[2;5r"));
    let (tall, bytes) = join(&s, 40, 14);
    assert!(contains(&bytes, "\x1b[6;9r"));
    assert_eq!((tall.active().cursor_y(), tall.active().cursor_x()), (6, 6));
}

#[test]
fn origin_mode_places_the_cursor_relative_to_the_margins_and_survives() {
    let mut s = open(40, 10);
    s.feed("\x1b[3;8r\x1b[?6h\x1b[2;5H");
    let (term, _) = join(&s, 40, 10);
    assert!(term.modes().origin);
    assert_eq!((term.active().cursor_y(), term.active().cursor_x()), (3, 4));
}

#[test]
fn no_title_for_a_session_that_never_set_one_and_no_banner_by_default() {
    let mut s = open(40, 10);
    s.feed("hello");
    let (_, bytes) = join(&s, 40, 10);
    assert!(!contains(&bytes, "\x1b]0;"), "the terminal keeps its own title");
    assert!(!contains(&bytes, "──"), "invisible until asked");
}

#[test]
fn a_client_of_another_width_gets_the_screen_row_by_row_and_the_history_reflowed() {
    let mut s = open(20, 3);
    s.feed(&format!("{}\r\none\r\ntwo\r\nthree", "c".repeat(30)));
    let (term, _) = join(&s, 60, 3);
    let shown = lines(&term.active());
    assert_eq!(shown[shown.len() - 3..], ["one", "two", "three"]);
    assert!(lines(&term.normal()).contains(&"c".repeat(30)));
}

#[test]
fn an_in_place_resync_leaves_the_alternate_screen_first_and_has_no_history() {
    let mut s = open(20, 3);
    s.feed("a\r\nb\r\nc\r\nd\r\ne");
    let mut term = Terminal::new(20, 3, 1000);
    term.write(b"\x1b[?1049hstale");
    let client = Client { rows: 3, cols: 20, cursor_row: Some(3), alt: Some(true), ..Client::default() };
    term.write(&join_with(&s.emulator, &s.tracker, client, Some(0), |_| Some("── skipped ──".to_owned())));
    assert!(!term.alternate_active());
    let shown = lines(&term.active());
    assert_eq!(shown[shown.len() - 3..], ["c", "d", "e"]);
    assert!(lines(&term.normal()).iter().any(|l| l == "── skipped ──"));
}

#[test]
fn capture_gives_whole_lines_however_they_wrapped_and_the_last_n() {
    let mut s = open(10, 3);
    s.feed(&format!("{}\r\nsecond\r\nthird\r\n", "z".repeat(25)));
    assert_eq!(s.emulator.capture(None, false), format!("{}\nsecond\nthird\n", "z".repeat(25)));
    assert_eq!(s.emulator.capture(Some(2), false), "second\nthird\n");
    s.feed("\x1b[31mred\x1b[0m");
    assert!(s.emulator.capture(Some(1), true).contains("\x1b[0;31mred"));
}

#[test]
fn capture_on_the_alternate_screen_shows_that_screen_under_the_history() {
    let mut s = open(20, 3);
    s.feed("a\r\nb\r\nc\r\nd\r\n\x1b[?1049h\x1b[Hin alt");
    assert_eq!(s.emulator.capture(None, false), "a\nb\nin alt\n");
}

#[test]
fn rows_a_join_writes_are_the_rows_the_emulator_holds() {
    for (cols, rows, script) in [
        (10, 4, "abcdefghijKLMNO\x1b[2;3H\x1b[1K"), // a wrapped row, and one that starts blank
        (4, 3, "abcdefgh\x1b[1;4H\x1b[41m\x1b[X\x1b[0m\x1b[3;1H"), // a row ending in an erased cell with a background
    ] {
        let mut s = open(cols, rows);
        s.feed(script);
        let (term, _) = join(&s, cols as usize, rows as usize);
        let n = rows as usize;
        let got = lines(&term.active());
        let want = lines(&s.emulator.term().active());
        assert_eq!(got[got.len() - n..], want[want.len() - n..], "{script:?}");
    }
}

#[test]
fn a_wide_character_that_did_not_fit_still_continues_its_row() {
    let mut s = open(5, 3);
    s.feed("abcd\u{4e2d}");
    let (term, _) = join(&s, 5, 3);
    assert_eq!(term.active().is_wrapped(term.active().base_y() + 1), Some(true));
}

#[test]
fn an_in_place_resync_starts_from_defaults_whatever_the_skipped_output_left_set() {
    let mut s = open(10, 4);
    s.feed("abcdefghijKLMNOPQ");
    let mut term = Terminal::new(10, 4, 1000);
    term.write(b"\x1b[?7l\x1b[?1000h\x1b=stale");
    let client = Client { rows: 4, cols: 10, cursor_row: Some(4), alt: Some(false), ..Client::default() };
    term.write(&join_with(&s.emulator, &s.tracker, client, Some(0), |_| None));
    let all = lines(&term.active());
    let shown: Vec<&String> = all[all.len() - 4..].iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(shown, ["abcdefghij", "KLMNOPQ"]);
    let m = term.modes();
    assert_eq!(m.mouse_protocol, MouseProtocol::None, "a mode the session never set does not survive");
    assert!(!m.application_keypad);
    assert!(m.wraparound);
}

#[test]
fn a_redraw_of_a_program_on_the_alternate_screen_leaves_the_main_screen_alone() {
    let mut s = open(20, 3);
    s.feed("main\x1b[?1049h\x1b[Hthe program");
    let mut term = Terminal::new(20, 3, 1000);
    term.write(b"main");
    let before = lines(&term.normal());
    let client =
        Client { rows: 3, cols: 20, cursor_row: Some(3), alt: Some(false), keep_main: true, ..Client::default() };
    term.write(&join_with(&s.emulator, &s.tracker, client, Some(0), |_| None));
    assert!(term.alternate_active());
    assert_eq!(term.active().line_text(0, true, 0, None).unwrap(), "the program");
    term.write(b"\x1b[?1049l");
    assert_eq!(lines(&term.normal()), before);
}

#[test]
fn a_pending_wrap_under_origin_mode_lands_on_its_own_row() {
    let mut s = open(10, 6);
    s.feed("\x1b[2;5r\x1b[?6h\x1b[2;1H0123456789");
    let (mut term, _) = join(&s, 10, 6);
    term.write(b"X");
    s.feed("X");
    let r = s.emulator.term().active();
    assert_eq!(lines(&term.active()), lines(&r));
    assert_eq!((term.active().cursor_y(), term.active().cursor_x()), (r.cursor_y(), r.cursor_x()));
}

#[test]
fn origin_mode_with_no_margins_in_a_taller_client_has_nothing_to_count_from() {
    let mut s = open(20, 4);
    s.feed("\x1b[?6h\x1b[2;3H");
    let (term, _) = join(&s, 20, 8);
    assert_eq!((term.active().cursor_y(), term.active().cursor_x()), (5, 2));
}

#[test]
fn a_pending_wrap_on_an_alternate_screen_with_history_of_its_own_writes_back_its_own_last_cell() {
    let mut s = open(10, 6);
    s.resize(10, 4); // shrinks while the main screen shows: the alternate keeps room
    let alt = (0..8).map(|i| format!("alt {i}")).collect::<Vec<_>>().join("\r\n");
    s.feed(&format!("\x1b[?1049h{alt}\r\n0123456789"));
    assert!(s.emulator.term().alternate().base_y() > 0, "the alternate buffer has history of its own");
    let (mut term, _) = join(&s, 10, 4);
    term.write(b"X");
    s.feed("X");
    let got = lines(&term.active());
    let want = lines(&s.emulator.term().active());
    assert_eq!(got[got.len() - 4..], want[want.len() - 4..]);
}

/// A tracking session whose shell marks its prompts with this token, keeping a history.
fn marked(cols: u32, rows: u32) -> Fed {
    let mut s = Fed::tracking(cols, rows, 10_000, true);
    s.pipeline = nmux_server::output::Pipeline::new(false, 0, Some("tok".into()), true);
    s
}

#[test]
fn a_terminal_that_joins_has_the_links_and_prompt_marks_of_what_it_is_shown() {
    let mut s = marked(30, 4);
    let prompt = |code: u32| format!("\x1b]133;D;{code};nmux=tok\x07\x1b]133;A;redraw=0\x07$ \x1b]133;B;nmux=tok\x07");
    s.feed(&prompt(0));
    s.feed("ls\r\n\x1b]133;C;cmdline_url=ls;nmux=tok\x07\x1b]8;;file:///etc/a\x07a\x1b]8;;\x07 b\r\n");
    s.feed(&prompt(1));
    let (term, bytes) = join(&s, 30, 4);
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("nmux=tok"), "a terminal is sent the standard marks: {text:?}");
    let got =
        nmux_term::cells::serialize_rows(&term.normal(), 0, term.normal().len(), None, nmux_term::cells::Extras::ALL);
    let got: Vec<&str> = got.iter().map(String::as_str).filter(|r| !r.is_empty()).collect();
    assert_eq!(
        got,
        [
            "\x1b]133;D;0\x07\x1b]133;A;redraw=0\x07$ \x1b]133;B\x07ls",
            "\x1b]133;C;cmdline_url=ls\x07\x1b]8;;file:///etc/a\x1b\\a\x1b]8;;\x1b\\ b",
            "\x1b]133;D;1\x07\x1b]133;A;redraw=0\x07$ ",
        ],
        "the terminal holds what the session's emulator does"
    );
}

#[test]
fn the_history_keeps_links_and_not_marks() {
    let mut s = marked(20, 3);
    s.feed("\x1b]133;A;redraw=0\x07$ \x1b]133;B;nmux=tok\x07x\r\n\x1b]8;;http://k\x07kept\x1b]8;;\x07\r\n");
    s.kept();
    let rows: Vec<&str> = s.keeper.as_ref().unwrap().rows.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(rows, ["$ x", "\x1b]8;;http://k\x1b\\kept\x1b]8;;\x1b\\"]);
}
