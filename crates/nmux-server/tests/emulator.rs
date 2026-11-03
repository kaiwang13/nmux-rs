//! `test/unit/emulator.test.js` and `test/unit/pins.test.js`.

mod common;

use common::{Fed, KeptLine, MemKeeper, T0, plain};
use nmux_server::output::{Emulator, Keeper, UnwrittenLine};

fn reset(n: usize) -> String {
    format!("\x1b[H{}\x1b[H", "\x1b[2K\x1b[1B".repeat(n))
}

fn screen_line(e: &Emulator, y: usize) -> String {
    let b = e.term().active();
    b.line_text(b.base_y() + y, true, 0, None).unwrap_or_default()
}

#[test]
fn fixed_is_240_by_150_aligned_once_and_a_reset_draws_at_row_150_minus_n_plus_1() {
    let mut s = Fed::fixed(40, 10_000, false);
    assert_eq!((s.emulator.cols(), s.emulator.rows()), (240, 150));
    assert_eq!(s.emulator.term().active().cursor_y(), 110);
    s.feed(&format!("{}top line\r\nsecond", reset(40)));
    assert_eq!(screen_line(&s.emulator, 110), "top line");
    assert_eq!(s.emulator.screen_text(s.tracker.screen_rows as usize).split('\n').nth(1), Some("second"));
    assert!(s.emulator.processed_offset() > 0);
}

#[test]
fn cpr_is_answered_in_pty_coordinates_with_the_question_mark_for_decxcpr() {
    let mut s = Fed::fixed(40, 10_000, false);
    s.feed(&format!("{}\r\n\r\nabc", reset(40)));
    let rows = s.tracker.screen_rows as usize;
    assert_eq!(s.emulator.cpr(rows, false, None), b"\x1b[3;4R");
    assert_eq!(s.emulator.cpr(rows, true, None), b"\x1b[?3;4R");
    s.feed("\x1b[?1049h\x1b[5;9H");
    assert_eq!(s.emulator.cpr(rows, false, None), b"\x1b[5;9R");
    let q = "\x1b[1;1Hq\x1b[6n";
    let at = s.emulator.processed_offset() + q.len() as u64;
    s.feed(&format!("{q}more text"));
    assert_eq!(s.emulator.cpr(rows, false, Some(at)), b"\x1b[1;2R", "where the query was, not after later text");
}

#[test]
fn decsc_and_1049_record_each_screen_saved_cursor_as_an_absolute_line() {
    let mut s = Fed::fixed(40, 10_000, false);
    s.feed("ab\x1b7");
    let b = s.emulator.normal();
    let line = b.base_y() + b.cursor_y();
    assert_eq!(s.emulator.saved_normal(), Some((2, line)));
    s.feed("\r\ncd\x1b[?1049hxy\x1b7");
    let b = s.emulator.normal();
    assert_eq!(s.emulator.saved_normal(), Some((2, b.base_y() + b.cursor_y())));
    assert_eq!(s.emulator.saved_alternate(), Some((4, 111)));
}

fn kept(lines: &[KeptLine]) -> Vec<(String, i64)> {
    lines.iter().map(|l| (l.text.clone(), l.at - T0)).collect()
}

#[test]
fn a_row_that_leaves_the_screen_keeps_the_time_it_was_printed_not_the_time_it_left() {
    let mut s = Fed::tracking(40, 5, 100, true);
    s.feed("early\r\n");
    s.wall += 60_000;
    s.feed(&format!("late\r\n{}", (0..10).map(|i| format!("x{i}")).collect::<Vec<_>>().join("\r\n")));
    s.wall += 60_000; // the program ends now, with rows still on the screen
    let mut want = vec![("early".to_owned(), 0), ("late".to_owned(), 60_000)];
    want.extend((0..10).map(|i| (format!("x{i}"), 60_000)));
    assert_eq!(kept(&s.kept()), want);
}

#[test]
fn a_line_printed_on_again_is_as_late_as_the_last_time_and_a_reflow_keeps_the_time_of_every_row() {
    let mut s = Fed::tracking(40, 5, 100, true);
    s.feed(&format!("{}\r\nprogress ", "a".repeat(60)));
    s.wall += 5000;
    s.feed(".");
    s.wall += 5000;
    s.feed("done\r\n");
    s.wall += 60_000;
    s.emulator.resize_to(20, 5); // the long line is three rows now, and the last is new
    s.feed(&format!("after\r\n{}", "\r\n".repeat(30)));
    let lines = s.kept();
    assert_eq!(
        kept(&lines[..3]),
        [("a".repeat(60), 0), ("progress .done".to_owned(), 10_000), ("after".to_owned(), 70_000)]
    );
}

#[test]
fn a_row_printed_on_before_the_cursor_goes_back_up_has_that_time_however_the_output_was_cut() {
    let mut got = Vec::new();
    for cut in [false, true] {
        let mut s = Fed::tracking(40, 5, 100, true);
        s.feed("top\r\n");
        s.wall += 5000;
        let later = "\x1b[3;1Hmiddle\x1b[H"; // printed on, and back to the top
        if cut {
            for b in later.as_bytes() {
                s.feed_bytes(&[*b]);
            }
        } else {
            s.feed(later);
        }
        got.push(kept(&s.kept()));
    }
    assert_eq!(got[0], [("top".to_owned(), 0), (String::new(), 0), ("middle".to_owned(), 5000)]);
    assert_eq!(got[1], got[0], "a byte at a time");
}

#[test]
fn what_the_history_does_not_have_yet_comes_as_whole_lines_numbered_on_from_it() {
    let mut s = Fed::tracking(40, 5, 100, true);
    s.feed(&format!("{}\r\n", (0..8).map(|i| format!("old {i}")).collect::<Vec<_>>().join("\r\n")));
    s.wall += 5000;
    s.feed(&format!("{}\r\nlast", "w".repeat(50)));
    let keeper = s.keeper.take().unwrap();
    assert_eq!(keeper.lines(), 6, "what left the screen");
    let line = |rows, at, text: &str| UnwrittenLine { rows, at, text: text.to_owned() };
    let screen = vec![
        line(1, T0, "old 6"),
        line(1, T0, "old 7"),
        line(2, T0 + 5000, &"w".repeat(50)),
        line(1, T0 + 5000, "last"),
    ];
    let got = s.emulator.unwritten(false, Some(&keeper as &dyn Keeper));
    assert_eq!((got.first, got.lines.clone()), (6, screen.clone()));
    let failed = MemKeeper { failed: true, ..keeper };
    let got = s.emulator.unwritten(false, Some(&failed as &dyn Keeper));
    let mut all: Vec<UnwrittenLine> = (0..6).map(|i| line(1, T0, &format!("old {i}"))).collect();
    all.extend(screen);
    assert_eq!((got.first, got.lines), (0, all), "all that is still here, numbered as the history numbered it");
}

#[test]
fn with_no_history_the_blank_rows_a_screen_starts_with_are_not_part_of_what_is_unwritten() {
    let mut e = Emulator::new(Some((40, 5)), 10_000);
    e.init(5, Some(40));
    e.feed(&plain(0, b"one\r\ntwo"), T0, None, &mut ());
    let got = e.unwritten(false, None);
    let line = |text: &str| UnwrittenLine { rows: 1, at: T0, text: text.to_owned() };
    assert_eq!((got.first, got.lines), (0, vec![line("one"), line("two")]));
}

#[test]
fn the_blank_rows_above_a_fixed_emulator_screen_are_not_history() {
    let mut s = Fed::fixed(5, 100, true);
    s.feed(&format!("\r\n{}", (0..200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\r\n")));
    let lines = s.kept();
    let mut want = vec![String::new()];
    want.extend((0..200).map(|i| format!("line {i}")));
    assert_eq!(lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>(), want, "the program's own blank line too");
    assert_eq!(lines[0].row, 0);
}

#[test]
fn rows_trimmed_after_a_full_reset_are_counted_however_the_writes_fell() {
    let lines = (0..300).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\r\n") + "\r\n";
    let mut one = Emulator::new(Some((20, 5)), 50);
    one.init(5, Some(20));
    let mut two = Emulator::new(Some((20, 5)), 50);
    two.init(5, Some(20));
    let all = format!("{lines}\x1bc{lines}");
    one.feed(&plain(0, all.as_bytes()), 0, None, &mut ());
    let first = format!("{lines}\x1bc");
    two.feed(&plain(0, first.as_bytes()), 0, None, &mut ());
    two.feed(&plain(first.len() as u64, lines.as_bytes()), 0, None, &mut ());
    assert_eq!(one.trimmed(), two.trimmed());
}

#[test]
fn the_alternate_screen_is_read_from_its_own_top_after_it_has_gained_history() {
    let mut e = Emulator::new(Some((20, 10)), 100);
    e.init(10, Some(20));
    e.resize_to(20, 6); // shrinks while the main screen shows: the alternate keeps room
    let alt = format!("\x1b[?1049h{}", (0..12).map(|i| format!("alt {i}")).collect::<Vec<_>>().join("\r\n"));
    e.feed(&plain(0, alt.as_bytes()), 0, None, &mut ());
    assert!(e.term().alternate().base_y() > 0, "the alternate buffer has history of its own");
    let (text, _, _) = e.since(None);
    assert_eq!(text.split('\n').collect::<Vec<_>>(), ["alt 6", "alt 7", "alt 8", "alt 9", "alt 10", "alt 11"]);
}

#[test]
fn a_character_whose_bytes_a_write_slice_would_split_comes_through_whole() {
    let mut e = Emulator::new(Some((100, 10)), 10_000);
    e.init(10, Some(100));
    let line = format!("xx{}", "…".repeat(30_000)); // one ends two bytes into it at 65536
    e.feed(&plain(0, format!("{line}\r\n").as_bytes()), 0, None, &mut ());
    assert_eq!(e.capture_lines(None, false, false).into_iter().find(|l| l.starts_with("xx")), Some(line));
}

#[test]
fn a_fixed_emulator_numbers_what_it_has_not_written_as_its_history_will() {
    let mut s = Fed::fixed(5, 100, true);
    s.feed(&format!("{}\r\n", (0..3).map(|i| format!("row {i}")).collect::<Vec<_>>().join("\r\n")));
    let keeper = s.keeper.take().unwrap();
    let live = s.emulator.unwritten(false, Some(&keeper as &dyn Keeper));
    s.keeper = Some(keeper);
    let mut row = live.first;
    let mut before = Vec::new();
    for l in &live.lines {
        if !l.text.is_empty() {
            before.push((row, l.text.clone()));
        }
        row += l.rows;
    }
    let after: Vec<_> = s.kept().into_iter().map(|l| (l.row, l.text)).collect();
    assert_eq!(before, after);
}

// ---- pins ----------------------------------------------------------------------------------------------------------

fn pinned(scrollback: usize) -> Emulator {
    let mut e = Emulator::new(Some((40, 10)), scrollback);
    e.init(10, Some(40));
    e
}

fn put(e: &mut Emulator, text: &str) {
    let at = e.processed_offset();
    e.feed(&plain(at, text.as_bytes()), 0, None, &mut ());
}

fn line_at(e: &Emulator, row: Option<u64>) -> Option<String> {
    let row = row?;
    e.lines_between(row, row + 1)?.into_iter().next()
}

fn find(e: &Emulator, text: &str) -> u64 {
    let b = e.normal();
    let y = (0..b.len()).find(|&y| b.line_text(y, true, 0, None).unwrap_or_default().starts_with(text)).expect(text);
    e.trimmed() + y as u64
}

fn long_lines(n: usize) -> String {
    format!("{}\r\n", (0..n).map(|i| format!("line {i} {}", "x".repeat(70))).collect::<Vec<_>>().join("\r\n"))
}

#[test]
fn a_pin_stays_on_its_line_when_the_terminal_changes_size() {
    for (name, cols, rows) in [("narrower", 20, 10), ("wider", 100, 10), ("shorter", 40, 6), ("taller", 40, 16)] {
        let mut e = pinned(1000);
        put(&mut e, &long_lines(30));
        let pin = e.pin(find(&e, "line 12 "));
        e.resize_to(cols, rows);
        assert!(line_at(&e, e.pin_row(pin)).unwrap().starts_with("line 12 "), "{name}");
    }
}

#[test]
fn a_pin_above_the_cursor_stays_on_its_line_with_the_cursor_among_wrapped_lines() {
    let mut e = pinned(1000);
    put(&mut e, &long_lines(8));
    let pin = e.pin(find(&e, "line 6 "));
    put(&mut e, "\x1b[H"); // a program moved it to the top
    for cols in [20, 100, 40] {
        e.resize_to(cols, 10);
        assert!(line_at(&e, e.pin_row(pin)).unwrap().starts_with("line 6 "), "at {cols}");
    }
}

#[test]
fn a_pin_below_the_cursor_is_not_pulled_onto_it() {
    let mut e = pinned(1000);
    put(&mut e, "above\r\nmiddle\r\nbelow\r\n\x1b[H");
    let pin = e.pin(find(&e, "below"));
    e.resize_to(30, 10);
    assert_eq!(line_at(&e, e.pin_row(pin)).as_deref(), Some("below"));
}

#[test]
fn with_the_buffer_full_a_pin_ends_up_where_its_line_did() {
    let mut e = pinned(100);
    put(&mut e, &long_lines(200));
    let pin = e.pin(find(&e, "line 190 "));
    e.resize_to(20, 10);
    assert!(line_at(&e, e.pin_row(pin)).unwrap().starts_with("line 190 "));
    e.resize_to(100, 10);
    assert!(line_at(&e, e.pin_row(pin)).unwrap().starts_with("line 190 "));
}

#[test]
fn a_line_a_reflow_pushed_out_of_the_buffer_is_known_to_be_gone() {
    let mut e = pinned(20);
    put(&mut e, &long_lines(40));
    let row = e.trimmed() + e.normal().base_y() as u64 - 15;
    let pin = e.pin(row);
    e.resize_to(10, 10);
    assert!(e.pin_row(pin).is_none_or(|r| r < e.trimmed()), "it is below what the buffer still holds");
}

#[test]
fn a_pin_part_way_along_a_wrapped_line_stays_part_way_along_it_through_a_change_of_height() {
    let mut e = pinned(1000);
    put(&mut e, &format!("{}\r\n", "y".repeat(200)));
    let start = find(&e, "yyy");
    let pin = e.pin(start + 2);
    e.resize_to(40, 6);
    assert_eq!(e.pin_row(pin).unwrap() - find(&e, "yyy"), 2);
}

#[test]
fn a_full_reset_leaves_nothing_a_pin_could_be_on() {
    let mut e = pinned(1000);
    put(&mut e, "one\r\ntwo\r\n");
    let pin = e.pin(find(&e, "two"));
    put(&mut e, "\x1bc");
    e.resize_to(30, 10);
    assert!(e.pin_row(pin).is_none_or(|r| r < e.trimmed()));
}
