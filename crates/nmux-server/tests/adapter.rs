//! `test/unit/adapter.test.js`.

use nmux_io::Time;
use nmux_server::output::{
    Chunk, ClientAdapter, ClientFlags, Context, Edit, EditKind, NOTICE_TITLE_MS, Phase, Pipeline, Titles, Tracker,
    rewrite_row,
};
use nmux_vt::seq::RowForm;
use nmux_wire::{Control, Frame, FrameDecoder};

const CAP: usize = 1_048_576;

struct Setup {
    tracker: Tracker,
    pipeline: Pipeline,
    a: ClientAdapter,
    titles: Titles,
    cap: usize,
    off: u64,
    now: Time,
    /// Bytes queued before the test began, as if the connection had not written them: what `writable` was in Node.
    filler: usize,
}

impl Setup {
    fn new(rows: u32, pty_rows: u32, writable: usize, cap: usize) -> Self {
        let mut a = ClientAdapter::new(120, rows, ClientFlags::default());
        if writable > 5 {
            a.send_output(&vec![0; writable - 5]);
        }
        let titles = Titles { brand: "nmux".into(), attention: "[needs you] ".into(), bell_on_attention: true };
        Self {
            tracker: Tracker::new(120, pty_rows),
            pipeline: Pipeline::new(true, 0, None, false),
            a,
            titles,
            cap,
            off: 0,
            now: Time::ZERO,
            filler: writable.saturating_sub(5).div_ceil(512 * 1024),
        }
    }

    fn render(&mut self, s: &str) {
        let chunks = self.pipeline.process(&mut self.tracker, self.off, s.as_bytes(), self.now);
        self.off += s.len() as u64;
        for c in &chunks {
            self.render_chunk(c);
        }
    }

    fn render_chunk(&mut self, c: &Chunk) {
        let cx = Context { titles: &self.titles, tracker: &self.tracker, queue_cap: self.cap };
        self.a.render(c, &cx);
    }

    fn tick(&mut self, ms: u64) {
        self.now = self.now.after(ms);
        for c in self.pipeline.on_time(&mut self.tracker, self.now) {
            self.render_chunk(&c);
        }
        if self.a.notice_until.is_some_and(|due| due <= self.now) {
            let cx = Context { titles: &self.titles, tracker: &self.tracker, queue_cap: self.cap };
            self.a.notice_ended(&cx);
        }
    }

    fn frames(&self) -> Vec<(bool, Vec<u8>, Option<Control>)> {
        let mut out = Vec::new();
        let mut bytes = self.a.out.pending();
        let mut d = FrameDecoder::new();
        while let Ok(Some((f, n))) = d.decode(bytes) {
            out.push(match f {
                Frame::Output(b) => (true, b.to_vec(), None),
                Frame::Control(c) => (false, Vec::new(), Some(c)),
                _ => (false, Vec::new(), None),
            });
            bytes = &bytes[n..];
        }
        out.drain(..self.filler.min(out.len()));
        out
    }

    fn output(&self) -> String {
        String::from_utf8(self.frames().into_iter().filter(|f| f.0).flat_map(|f| f.1).collect()).unwrap()
    }

    fn controls(&self) -> Vec<Control> {
        self.frames().into_iter().filter_map(|f| f.2).collect()
    }
}

fn setup() -> Setup {
    Setup::new(60, 40, 0, CAP)
}

#[test]
fn rewrite_row_keeps_each_form_and_its_column() {
    assert_eq!(rewrite_row(RowForm::Home, Some(1), 21), b"\x1b[21;1H");
    assert_eq!(rewrite_row(RowForm::Cup, Some(7), 25), b"\x1b[25;7H");
    assert_eq!(rewrite_row(RowForm::Cup, None, 25), b"\x1b[25H");
    assert_eq!(rewrite_row(RowForm::Hvp, Some(2), 23), b"\x1b[23;2f");
    assert_eq!(rewrite_row(RowForm::Vpa, None, 29), b"\x1b[29d");
}

#[test]
fn client_rows_less_render_rows_shifts_homes_and_absolute_rows() {
    let mut tall = Setup::new(60, 40, 0, CAP);
    tall.a.go_live();
    tall.render(&format!("\x1b[H{}\x1b[Hx\x1b[5;3H", "\x1b[2K\x1b[1B".repeat(40)));
    assert_eq!(tall.output(), format!("\x1b[21;1H{}\x1b[21;1Hx\x1b[25;3H", "\x1b[2K\x1b[1B".repeat(40)));
    let mut same = Setup::new(40, 40, 0, CAP);
    same.a.go_live();
    same.render("\x1b[Hy\x1b[5;3H");
    same.tick(100);
    assert_eq!(same.output(), "\x1b[Hy\x1b[5;3H");
}

#[test]
fn queries_and_osc_52_never_reach_clients_and_leaving_the_alternate_screen_resets_margins() {
    let mut s = setup();
    s.a.go_live();
    s.render("\x1b[c\x1b]52;c;Zm9v\x07\x1b[?1049h\x1b[3;1Hv\x1b[?1049l");
    assert_eq!(s.output(), "\x1b[?1049h\x1b[3;1Hv\x1b[?1049l\x1b7\x1b[r\x1b8");
}

#[test]
fn a_clipboard_write_reaches_a_client_only_while_it_is_given_it_and_a_read_never() {
    let mut s = setup();
    s.a.go_live();
    s.a.clipboard = true;
    s.render("a\x1b]52;c;Zm9v\x07b\x1b]52;c;?\x07c");
    assert_eq!(s.output(), "a\x1b]52;c;Zm9v\x07bc");
    s.a.clipboard = false;
    s.render("\x1b]52;c;YmFy\x1b\\d");
    assert_eq!(s.output(), "a\x1b]52;c;Zm9v\x07bcd");
}

#[test]
fn titles_get_the_notice_for_8_s_and_the_needs_you_prefix_with_one_bell() {
    let mut s = setup();
    s.a.go_live();
    s.render("\x1b]0;✳ work\x07");
    let cx = Context { titles: &s.titles, tracker: &s.tracker, queue_cap: s.cap };
    s.a.notice("info", "SIZE", "100x30", s.now, &cx);
    assert!(s.output().ends_with("\x1b]0;[nmux: 100x30] ✳ work\x07"));
    assert_eq!(
        s.controls().last(),
        Some(&Control::Notice { level: "info".into(), code: "SIZE".into(), text: "100x30".into() })
    );
    s.tick(NOTICE_TITLE_MS);
    assert!(s.output().ends_with("\x1b]0;✳ work\x07"));
    let cx = Context { titles: &s.titles, tracker: &s.tracker, queue_cap: s.cap };
    s.a.set_attention(true, &cx);
    assert!(s.output().ends_with("\x07\x1b]0;[needs you] ✳ work\x07"));
    let cx = Context { titles: &s.titles, tracker: &s.tracker, queue_cap: s.cap };
    s.a.set_attention(true, &cx);
    assert_eq!(s.output().matches("\x07\x1b]0;[needs you]").count(), 1);
    let cx = Context { titles: &s.titles, tracker: &s.tracker, queue_cap: s.cap };
    s.a.set_attention(false, &cx);
    assert!(s.output().ends_with("\x1b]0;✳ work\x07"));
}

#[test]
fn a_title_of_nmux_own_waits_for_a_ground_state_boundary() {
    let mut s = setup();
    s.a.go_live();
    s.render("abc\x1b[3");
    let before = s.output();
    let cx = Context { titles: &s.titles, tracker: &s.tracker, queue_cap: s.cap };
    s.a.notice("info", "X", "hi", s.now, &cx);
    assert_eq!(s.output(), before);
    s.render("1mdef");
    assert!(s.output().ends_with("\x1b]0;[nmux: hi] \x07"));
}

#[test]
fn joining_renders_nothing_before_arm_join_holds_after_it_and_sends_it_on_go_live() {
    let mut s = Setup::new(60, 40, 10_000_000, 65536);
    s.render("before");
    s.a.arm_join(&s.tracker);
    s.render("after");
    assert_eq!(s.output(), "");
    assert_eq!(s.a.dropped, None);
    s.a.go_live();
    assert_eq!(s.output(), "after");
}

#[test]
fn a_client_past_the_cap_is_never_dropped_output_for_it_stops_until_it_is_redrawn() {
    let mut s = Setup::new(60, 40, 65530, 65536);
    s.a.go_live();
    s.render("0123456789");
    assert_eq!(s.a.dropped, None, "still attached");
    assert!(s.a.behind);
    s.render("abcde");
    assert_eq!(s.a.skipped, 15);
    assert_eq!(s.output(), "", "nothing queued past the cap");
    s.a.arm_resync(&s.tracker);
    assert_eq!((s.a.behind, s.a.skipped, s.a.phase, s.a.resyncing), (false, 0, Phase::Joining, true));
    s.render("from here");
    s.a.go_live();
    assert_eq!(s.output(), "from here");
}

fn alt_chunk(set: bool) -> Chunk {
    let bytes = if set { b"\x1b[?1049h".to_vec() } else { b"\x1b[?1049l".to_vec() };
    let kind = if set { EditKind::AltEnter { saves_cursor: true } } else { EditKind::AltExit };
    Chunk {
        start_offset: 0,
        end_offset: 8,
        edits: vec![Edit { kind, start: 0, end: 8 }],
        bytes,
        ground_after: true,
        cut: false,
        wipes: true,
        resets: Vec::new(),
        text: String::new(),
    }
}

#[test]
fn alt_follows_what_was_sent_a_skipped_chunk_leaving_the_alternate_screen_did_not_leave_it() {
    let mut s = Setup::new(60, 40, 65530, 65536);
    s.a.go_live();
    s.a.alt = true;
    s.render_chunk(&alt_chunk(false));
    assert!(s.a.behind);
    assert!(s.a.alt, "the terminal is still there, so the redraw has to take it back");
}

#[test]
fn alt_follows_what_is_held_a_plain_chunk_during_a_join_does_not_undo_an_alt_enter() {
    let mut s = setup();
    s.a.arm_join(&s.tracker);
    s.render_chunk(&alt_chunk(true));
    s.render("plain");
    s.a.go_live();
    assert!(s.a.alt);
}

#[test]
fn output_held_during_a_join_is_bounded_past_that_the_client_falls_behind() {
    let mut s = Setup::new(60, 40, 0, 65536);
    s.a.arm_join(&s.tracker);
    let mut behind = 0;
    for _ in 0..5 {
        s.render(&"x".repeat(65536));
        if std::mem::take(&mut s.a.became_behind) {
            behind += 1;
        }
    }
    assert_eq!(behind, 1);
    s.a.go_live();
    assert_eq!(s.output(), "", "what was held has gone stale: the redraw carries it");
    assert!(s.a.behind);
}

#[test]
fn a_client_that_went_below_the_floor_during_a_join_stays_paused_when_it_ends() {
    let mut s = setup();
    s.a.arm_join(&s.tracker);
    s.a.phase = Phase::Paused;
    s.render("held");
    s.a.go_live();
    assert_eq!(s.a.phase, Phase::Paused);
    assert_eq!(s.output(), "");
}

#[test]
fn paused_renders_nothing() {
    let mut s = setup();
    s.a.go_live();
    s.a.phase = Phase::Paused;
    s.render("hidden");
    assert_eq!(s.output(), "");
}

#[test]
fn a_terminal_is_told_the_programs_keyboard_flags_as_one_entry_taken_off_before_it_changes_screens() {
    let mut s = Setup::new(40, 40, 0, CAP);
    s.a.go_live();
    let mut seen = 0;
    let mut sent = |s: &mut Setup, what: &str| {
        s.render(what);
        let all = s.output();
        let new = all[seen..].to_owned();
        seen = all.len();
        new
    };
    assert_eq!(
        sent(&mut s, "\x1b[>1u\x1b[>3ua"),
        "\x1b[>1u\x1b[=3;1ua",
        "the program's push, then a set of nmux's entry"
    );
    assert_eq!(
        sent(&mut s, "\x1b[?1049hb\x1b[>8u"),
        "\x1b[<u\x1b[?1049hb\x1b[>8u",
        "off before the other screen, which has its own"
    );
    assert_eq!(
        sent(&mut s, "\x1b[?1049l"),
        "\x1b[<u\x1b[?1049l\x1b7\x1b[r\x1b8\x1b[>3u",
        "and on again with the main screen's"
    );
    assert_eq!(sent(&mut s, "\x1b[<u\x1b[<u\x1b[<u"), "\x1b[=1;1u\x1b[<u", "a pop of nothing says nothing");
    assert_eq!(s.a.keyboard, 0);
    assert_eq!(sent(&mut s, "\x1b[>1u\x1bc"), "\x1b[>1u\x1b[<u\x1bc");
}

#[test]
fn a_terminal_that_fell_behind_was_told_nothing_it_did_not_get() {
    let mut s = Setup::new(40, 40, 65530, 65536);
    s.a.go_live();
    s.render("\x1b[>1u");
    s.render(&"x".repeat(70_000));
    assert!(s.a.behind);
    s.render("\x1b[<u\x1b[>4u");
    assert_eq!(s.a.keyboard, 1, "what reached it");
}
