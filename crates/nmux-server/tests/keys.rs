//! `test/unit/lastline.test.js` and `test/unit/guard.test.js`.

use nmux_io::Time;
use nmux_server::input::guard::KeyGuard;
use nmux_server::input::lastline::LastLine;
use nmux_vt::keys::KeyClass;
use nmux_vt::{InputKind, InputToken};

/// Forwards tokens and keeps the session's byte total as the session does.
#[derive(Default)]
struct Driver {
    x: LastLine,
    total: u64,
}

impl Driver {
    /// One token per character.
    fn typed(&mut self, client: &str, s: &str) {
        for ch in s.chars() {
            self.seq(client, &ch.to_string());
        }
    }

    fn seq(&mut self, client: &str, s: &str) {
        self.total += s.len() as u64;
        self.x.on_forwarded(client, &InputToken { kind: InputKind::Seq, bytes: s.as_bytes() }, self.total);
    }

    fn other(&mut self, s: &str) {
        self.total += s.len() as u64;
    }

    /// What an exit makes of the last line, as an embedding program does.
    fn exit0(&mut self) -> Option<String> {
        let line = self.x.take(self.total)?;
        let t = line.text.to_lowercase();
        let word = t.trim_end().strip_prefix('/')?;
        (word == "exit" || word == "quit").then_some(line.client)
    }
}

#[test]
fn an_exit_line_typed_by_one_client_is_attributed_to_it() {
    for line in ["/exit\r", "/quit\r", "/EXIT\r", "/exit \r", "/exit\n"] {
        let mut d = Driver::default();
        d.typed("A", line);
        assert_eq!(d.exit0().as_deref(), Some("A"), "{line:?}");
    }
    for line in ["/exitfoo\r", "/ exit\r", "exit\r"] {
        let mut d = Driver::default();
        d.typed("A", line);
        assert_eq!(d.exit0(), None, "{line:?}");
    }
}

#[test]
fn backspace_editing_still_counts() {
    let mut d = Driver::default();
    d.typed("A", "/exig\x7ft\r");
    assert_eq!(d.exit0().as_deref(), Some("A"));
}

#[test]
fn the_same_text_split_across_two_clients_never_counts() {
    let mut d = Driver::default();
    d.typed("A", "/ex");
    d.typed("B", "it\r");
    assert_eq!(d.exit0(), None);
    let mut e = Driver::default();
    for (c, ch) in [("A", "/"), ("B", "e"), ("A", "x"), ("B", "i"), ("A", "t"), ("A", "\r")] {
        e.typed(c, ch);
    }
    assert_eq!(e.exit0(), None);
}

#[test]
fn an_arrow_key_mid_draft_spoils_it() {
    let mut d = Driver::default();
    d.typed("A", "/ex");
    d.seq("A", "\x1b[A");
    d.typed("A", "it\r");
    assert_eq!(d.exit0(), None);
}

#[test]
fn a_paste_never_counts() {
    let mut d = Driver::default();
    d.x.on_paste();
    d.x.on_forwarded("A", &InputToken { kind: InputKind::PasteData, bytes: b"/exit\r" }, 6);
    assert_eq!(d.x.take(6), None);
}

#[test]
fn a_line_followed_by_any_later_write_is_never_taken() {
    let mut d = Driver::default();
    d.typed("A", "/quit\r");
    d.typed("A", "h");
    assert_eq!(d.exit0(), None);
    let mut e = Driver::default();
    e.typed("A", "/exit\r");
    e.other("/exit\r"); // the server's own write goes straight to the holder
    assert_eq!(e.exit0(), None);
}

#[test]
fn take_clears_the_line() {
    let mut d = Driver::default();
    d.typed("A", "/exit\r");
    assert!(d.x.take(d.total).is_some());
    assert_eq!(d.exit0(), None);
}

#[test]
fn digits_and_spaces_do_not_break_a_draft() {
    let mut d = Driver::default();
    d.typed("A", "a 1\x7f\x7f\x7f/exit\r");
    assert_eq!(d.exit0().as_deref(), Some("A"));
}

// ---- the key guard -------------------------------------------------------------------------------------------------

struct Guarded {
    g: KeyGuard,
    written: Vec<&'static str>,
    held: usize,
    seq: u32,
    now: Time,
}

impl Guarded {
    fn new() -> Self {
        Self {
            g: KeyGuard::new(1000, &[KeyClass::C, KeyClass::D]),
            written: Vec::new(),
            held: 0,
            seq: 0,
            now: Time::ZERO,
        }
    }

    fn offer(&mut self, class: KeyClass) {
        let (written, seq) = (&mut self.written, &mut self.seq);
        let sent = self.g.offer(class, self.now, |b| {
            written.push(if b == b"\x03" { "^C" } else { "^D" });
            *seq += 1;
            *seq
        });
        if sent.is_none() {
            self.held += 1;
        }
    }

    fn tick(&mut self, ms: u64) {
        self.now = self.now.after(ms);
    }
}

#[test]
fn press_two_is_held_until_the_first_was_read_answered_and_a_second_passed() {
    let mut s = Guarded::new();
    s.offer(KeyClass::C);
    assert_eq!(s.written, ["^C"]);
    s.offer(KeyClass::C);
    assert_eq!(s.held, 1);
    s.g.on_consumed(s.seq);
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 1, "read, but no output yet");
    s.g.on_data(s.now);
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 1, "output seen, the margin not over");
    s.tick(1000);
    s.offer(KeyClass::C);
    assert_eq!(s.written, ["^C", "^C"]);
}

#[test]
fn output_before_the_press_was_read_does_not_count_as_the_answer() {
    let mut s = Guarded::new();
    s.offer(KeyClass::D);
    s.g.on_data(s.now);
    s.g.on_consumed(s.seq);
    s.tick(5000);
    s.offer(KeyClass::D);
    assert_eq!(s.written.len(), 1);
    s.g.on_data(s.now);
    s.tick(1000);
    s.offer(KeyClass::D);
    assert_eq!(s.written.len(), 2);
}

#[test]
fn a_program_that_stalled_never_gets_the_second_press_before_reading_the_first() {
    let mut s = Guarded::new();
    s.offer(KeyClass::C);
    s.tick(2000);
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 1);
    s.g.on_consumed(s.seq);
    s.g.on_data(s.now);
    s.tick(999);
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 1);
}

#[test]
fn c_and_d_are_guarded_apart_a_wrong_watch_does_nothing_and_reset_forgets() {
    let mut s = Guarded::new();
    s.offer(KeyClass::C);
    s.offer(KeyClass::D);
    assert_eq!(s.written, ["^C", "^D"]);
    s.g.on_consumed(999);
    s.g.on_data(s.now);
    s.tick(5000);
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 2);
    s.g.reset();
    s.offer(KeyClass::C);
    assert_eq!(s.written.len(), 3);
}
