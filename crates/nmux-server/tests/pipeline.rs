//! `test/unit/pipeline.test.js`.

use nmux_io::Time;
use nmux_server::output::{Chunk, EditKind, Pipeline, Reset, Tracker};
use nmux_vt::seq::{QueryKind, RowForm};

const NONE: Vec<Chunk> = Vec::new();

/// A full repaint of `n` rows.
fn reset(n: usize) -> String {
    format!("\x1b[H{}\x1b[H", "\x1b[2K\x1b[1B".repeat(n))
}

struct Setup {
    tracker: Tracker,
    p: Pipeline,
    off: u64,
    now: Time,
}

impl Setup {
    fn new(rows: u32) -> Self {
        Self {
            tracker: Tracker::new(120, rows),
            p: Pipeline::new(true, 0, None, false).keep_text(),
            off: 0,
            now: Time::ZERO,
        }
    }

    fn feed(&mut self, s: &str) -> Vec<Chunk> {
        let bytes = s.as_bytes();
        let out = self.p.process(&mut self.tracker, self.off, bytes, self.now);
        self.off += bytes.len() as u64;
        out
    }

    /// Lets time pass, and returns what timers let go of.
    fn tick(&mut self, ms: u64) -> Vec<Chunk> {
        self.now = self.now.after(ms);
        self.p.on_time(&mut self.tracker, self.now)
    }
}

fn kinds(chunks: &[Chunk]) -> Vec<&'static str> {
    chunks
        .iter()
        .flat_map(|c| &c.edits)
        .map(|e| match e.kind {
            EditKind::Drop(_) => "drop",
            EditKind::Row { .. } => "row",
            EditKind::AltEnter { .. } => "alt-enter",
            EditKind::AltExit => "alt-exit",
            EditKind::Title(_) => "title",
            EditKind::Clipboard => "clipboard",
            EditKind::Decsc => "decsc",
            EditKind::Resize { .. } => "resize",
            EditKind::Margins { .. } => "margins",
            EditKind::Mark { .. } => "mark",
            EditKind::Erase => "erase",
            EditKind::Region { .. } => "region",
            EditKind::Keyboard(_) => "keyboard",
        })
        .collect()
}

fn rows(c: &Chunk) -> Vec<(RowForm, u32, Option<u32>, u32)> {
    c.edits
        .iter()
        .filter_map(|e| match e.kind {
            EditKind::Row { form, row, col, render_rows } => Some((form, row, col, render_rows)),
            _ => None,
        })
        .collect()
}

#[test]
fn queries_are_dropped_titles_clipboard_and_decsc_are_annotated_offsets_are_chunk_relative() {
    let mut s = Setup::new(40);
    let out = s.feed("a\x1b[c\x1b]0;hello\x07\x1b]52;c;Zm9v\x07\x1b7b");
    let c = &out[0];
    assert_eq!(kinds(&out), ["drop", "title", "clipboard", "decsc"]);
    assert_eq!(c.edits[0].kind, EditKind::Drop(QueryKind::Da1));
    assert_eq!(c.edits[1].kind, EditKind::Title("hello".into()));
    assert_eq!(s.tracker.title, "hello");
    assert_eq!(c.raw(&c.edits[0]), b"\x1b[c");
    assert_eq!((c.start_offset, c.end_offset, c.ground_after), (0, c.bytes.len() as u64, true));
}

/// What reaches a terminal of these chunks that is given no clipboard write: all but what is dropped, and the writes.
fn shown(chunks: &[Chunk]) -> String {
    let mut out = Vec::new();
    for c in chunks {
        let mut pos = 0;
        for e in c.edits.iter().filter(|e| matches!(e.kind, EditKind::Drop(_) | EditKind::Clipboard)) {
            out.extend_from_slice(&c.bytes[pos..e.start]);
            pos = e.end;
        }
        out.extend_from_slice(&c.bytes[pos..]);
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn a_clipboard_read_is_a_query_nobody_answers_and_a_write_too_long_or_too_slow_to_hold_whole_reaches_no_terminal() {
    let mut s = Setup::new(40);
    let out = s.feed("a\x1b]52;c;?\x07b");
    assert_eq!(out[0].edits.iter().map(|e| &e.kind).collect::<Vec<_>>(), [&EditKind::Drop(QueryKind::Other)]);
    assert_eq!(shown(&out), "ab");

    // longer than the lexer holds, which cuts it where feeds end
    let mut s = Setup::new(40);
    let mut out = s.feed("a\x1b]52;c;");
    for _ in 0..20 {
        out.extend(s.feed(&"QUJD".repeat(16_384)));
    }
    out.extend(s.feed("QUJD\x07b"));
    out.extend(s.tick(150));
    assert!(kinds(&out).iter().all(|k| *k == "drop"), "{:?}", kinds(&out));
    assert_eq!(shown(&out), "ab");

    // a program that stopped half way for longer than a sequence is held: the rest comes as text, then its terminator
    let mut s = Setup::new(40);
    let mut out = s.feed("a\x1b]52;c;QUJD");
    out.extend(s.tick(150));
    out.extend(s.feed("QU"));
    out.extend(s.feed("JD\x1b\\b\x07c"));
    out.extend(s.tick(150));
    assert_eq!(shown(&out), "ab\x07c", "a bell after it is the program's");

    // nothing else that was held too long is touched
    let mut s = Setup::new(40);
    let mut out = s.feed("a\x1b]2;ti");
    out.extend(s.tick(150));
    out.extend(s.feed("tle\x07b"));
    assert_eq!(shown(&out), "a\x1b]2;title\x07b");
}

#[test]
fn a_question_about_the_colour_scheme_goes_on_to_the_terminals_and_is_counted() {
    let mut s = Setup::new(40);
    s.tracker.scheme.told = Some(1);
    let out = s.feed("\x1b[?996n\x1b[?996n");
    assert!(kinds(&out).is_empty(), "not a query the holder answers");
    assert_eq!(out[0].bytes, b"\x1b[?996n\x1b[?996n");
    assert_eq!(s.tracker.scheme.asked, 2);
    s.feed("\x1b[?2031h");
    assert_eq!(s.tracker.scheme.told, None, "turning reports on makes the next one news");
}

#[test]
fn a_programs_keyboard_flags_are_edits_saying_the_flags_of_the_screen_it_is_on_from_there() {
    let mut s = Setup::new(40);
    let out = s.feed("\x1b[>1u\x1b[=2;2ua\x1b[?1049h\x1b[>4u\x1b[?1049l\x1b[<u");
    let said: Vec<(u8, usize)> = out
        .iter()
        .flat_map(|c| &c.edits)
        .filter_map(|e| match e.kind {
            EditKind::Keyboard(f) => Some((f, e.end - e.start)),
            _ => None,
        })
        .collect();
    // a push, a set adding 2, the alternate screen's own push, the main screen's flags once it is back (no bytes), a pop
    assert_eq!(said, [(1, 5), (3, 7), (4, 5), (3, 0), (0, 4)]);
    assert_eq!(s.tracker.modes.keyboard(), 0);
    let ris = s.feed("\x1b[>1u\x1bc");
    assert_eq!(kinds(&ris), ["keyboard", "keyboard", "region"], "RIS is told as none, before it");
    assert_eq!(ris[0].edits[1].kind, EditKind::Keyboard(0));
    assert_eq!(ris[0].edits[1].start, ris[0].edits[1].end);
}

#[test]
fn a_reset_with_n_equal_to_rows_annotates_both_homes_and_is_reported() {
    let mut s = Setup::new(40);
    let out = s.feed(&format!("x{}repaint", reset(40)));
    let c = &out[0];
    assert_eq!(rows(c), [(RowForm::Home, 1, Some(1), 40), (RowForm::Home, 1, Some(1), 40)]);
    assert_eq!(c.resets, [Reset { n: 40, render_rows: 40, offset: 1 }]);
    assert_eq!((s.tracker.screen_rows, s.tracker.last_reset_offset, s.tracker.census.bare_home), (40, Some(1), 0));
}

#[test]
fn a_reset_split_across_reads_is_held_and_emitted_whole() {
    let mut s = Setup::new(10);
    let r = reset(10);
    let first = s.feed(&format!("ab{}", &r[..20]));
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].bytes, b"ab");
    let second = s.feed(&format!("{}z", &r[20..]));
    assert_eq!(second[0].resets.len(), 1);
    assert_eq!(second[0].resets[0].n, 10);
}

#[test]
fn n_equal_to_a_recent_row_count_is_taken_and_any_other_falls_back_to_the_pty() {
    let mut s = Setup::new(40);
    s.tracker.note_resize(120, 30, 0);
    let a = s.feed(&format!(".{}", reset(40)));
    assert_eq!(a[0].resets[0].render_rows, 40);
    let b = s.feed(&reset(35));
    assert_eq!(b[0].resets[0].render_rows, 30);
    assert_eq!(s.tracker.census.reset_mismatch, 1);
}

#[test]
fn a_bare_home_that_is_not_a_reset_gets_the_pty_rows_and_is_counted() {
    let mut s = Setup::new(24);
    let out = s.feed("\x1b[Hhello");
    assert_eq!(rows(&out[0]).iter().map(|r| r.3).collect::<Vec<_>>(), [24]);
    assert_eq!(kinds(&out), ["row"]);
    assert_eq!(s.tracker.census.bare_home, 1);
}

#[test]
fn the_reset_hold_resolves_as_not_a_reset_after_100_ms() {
    let mut s = Setup::new(24);
    assert_eq!(s.feed("\x1b[H\x1b[2K\x1b[1B"), NONE);
    assert_eq!(s.p.deadline(), Some(Time::from_ms(100)));
    assert_eq!(s.tick(99), NONE);
    let timed = s.tick(1);
    assert_eq!(timed.len(), 1);
    assert_eq!(rows(&timed[0])[0].3, 24);
    assert!(timed[0].ground_after);
}

#[test]
fn main_screen_cup_hvp_vpa_are_row_edits_and_alternate_screen_ones_are_not() {
    let mut s = Setup::new(40);
    let out = s.feed("\x1b[5;7H\x1b[3f\x1b[9d");
    let got: Vec<_> = rows(&out[0]).iter().map(|r| (r.0, r.1, r.2)).collect();
    assert_eq!(got, [(RowForm::Cup, 5, Some(7)), (RowForm::Hvp, 3, Some(1)), (RowForm::Vpa, 9, None)]);
    assert_eq!(s.tracker.census.absolute, 3);
    let d = s.feed("\x1b[?1049h\x1b[5;7H\x1b[H\x1b[2J\x1b[?1049l");
    assert_eq!(kinds(&d), ["alt-enter", "alt-exit"]);
    assert_eq!((s.tracker.census.absolute, s.tracker.census.ed2, s.tracker.alt), (3, 0, false));
}

#[test]
fn scrollback_hostile_sequences_on_the_main_screen_are_counted() {
    let mut s = Setup::new(40);
    s.feed("\x1b[2J\x1b[3J\x1bc\x1b[1;10r\x1b[2S\x1b[T\x1b[?1047h\x1b[?1047l");
    let c = s.tracker.census;
    assert_eq!([c.ed2, c.ed3, c.ris, c.decstbm, c.su, c.sd, c.alt47], [1, 1, 1, 1, 1, 1, 1]);
}

#[test]
fn resizes_apply_when_processing_passes_their_offset() {
    let mut s = Setup::new(40);
    s.feed("0123456789");
    s.tracker.note_resize(100, 20, 12);
    s.feed("ab");
    assert_eq!(s.tracker.pty_rows, 40);
    let c = s.feed("\x1b[Hx");
    assert_eq!(s.tracker.pty_rows, 20);
    assert_eq!(rows(&c[0])[0].3, 20);
    assert_eq!(s.tracker.applied_rows, [40, 20]);
    assert_eq!(s.tracker.last_resize_offset, Some(12));
}

#[test]
fn an_incomplete_sequence_is_held_and_after_100_ms_let_go_as_partial() {
    let mut s = Setup::new(40);
    let c = s.feed("abc\x1b[3");
    assert_eq!(c[0].bytes, b"abc");
    assert!(!c[0].ground_after);
    assert!(!s.p.quiescent());
    let timed = s.tick(100);
    assert_eq!(timed.len(), 1);
    assert_eq!(timed[0].bytes, b"\x1b[3");
    assert!(!timed[0].ground_after);
    assert!(s.p.quiescent());
}

#[test]
fn the_sgr_pen_is_tracked_for_the_join_snapshot() {
    let mut s = Setup::new(40);
    s.feed("\x1b[1m\x1b[38;2;1;2;3mx");
    assert_eq!(s.tracker.pen.lists(), ["1", "38;2;1;2;3"]);
    s.feed("\x1b[0;4m");
    assert_eq!(s.tracker.pen.lists(), ["0;4"]);
    s.feed("\x1b[m");
    assert_eq!(s.tracker.pen.lists(), Vec::<String>::new());
    for i in 1..=70 {
        s.feed(&format!("\x1b[{i}m"));
    }
    assert_eq!(s.tracker.pen.lists().len(), 64, "a pen keeps its last 64 lists");
    assert_eq!(s.tracker.pen.lists()[0], "7");
}

#[test]
fn chunk_text_carries_printable_text_and_flush_resolves_holds() {
    let mut s = Setup::new(40);
    let c = s.feed("\x1b[1mThe program has been suspended\x1b[22m\r\n");
    assert!(c[0].text.contains("has been suspended"));
    s.feed("\x1b[H\x1b[2K");
    let out = s.p.flush(&mut s.tracker, s.now).unwrap();
    assert_eq!(out.bytes, b"\x1b[H\x1b[2K");
}

#[test]
fn offsets_that_overlap_are_skipped_and_a_gap_restarts_the_lexer() {
    let mut s = Setup::new(40);
    s.p.process(&mut s.tracker, 0, b"hello", Time::ZERO);
    let dup = s.p.process(&mut s.tracker, 3, b"loXY", Time::ZERO);
    assert_eq!(dup[0].bytes, b"XY");
    let gap = s.p.process(&mut s.tracker, 100, b"Z", Time::ZERO);
    assert_eq!(gap[0].start_offset, 100);
}

#[test]
fn a_repaint_keeps_every_row_rewritten_origin_mode_or_not() {
    let mut s = Setup::new(40);
    s.feed("\x1b[?6h");
    let c = s.feed("\x1b[5;1Hx");
    assert_eq!(kinds(&c), ["row"]);
}

#[test]
fn tracking_puts_each_resize_where_it_took_effect_and_leaves_origin_rows_alone() {
    let mut tracker = Tracker::new(80, 24);
    let mut p = Pipeline::new(false, 0, None, true);
    tracker.note_resize(100, 30, 3);
    let out = p.process(&mut tracker, 0, b"abcdef\x1b[?6h\x1b[5;1H\x1b[2J", Time::ZERO);
    assert_eq!(kinds(&out), ["resize", "erase"]);
    // at the first token from its offset on: a run of text is not cut for it
    assert_eq!((out[0].edits[0].start, out[0].edits[0].end), (6, 6));
    tracker.note_resize(90, 20, 21);
    let settled = p.settle(&mut tracker).unwrap();
    assert_eq!(settled.edits[0].kind, EditKind::Resize { cols: 90, rows: 20 });
}
