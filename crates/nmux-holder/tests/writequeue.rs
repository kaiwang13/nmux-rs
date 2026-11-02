//! `test/unit/writequeue.test.js`, on a clock that is a value.

use nmux_holder::{Enqueued, Timer, WriteQueue, Written};
use nmux_io::{Time, Timers};

/// The queue, its timers, and everything it has written, as latin1 text.
struct Setup {
    q: WriteQueue,
    timers: Timers<Timer>,
    now: Time,
    out: Vec<String>,
    written: Vec<(u32, u64, bool)>,
    expired: usize,
}

impl Setup {
    fn new(cap: usize) -> Self {
        Self {
            q: WriteQueue::new(cap, 60, 1500),
            timers: Timers::new(),
            now: Time::ZERO,
            out: Vec::new(),
            written: Vec::new(),
            expired: 0,
        }
    }

    fn take(&mut self, written: Vec<Written>) {
        for w in written {
            self.out.push(w.bytes.iter().map(|&b| char::from(b)).collect());
            self.written.push((w.watch_id, w.end, w.lone_esc));
        }
    }

    fn enqueue(&mut self, bytes: &[u8], lone_esc: bool, watch_id: u32, backlog: usize) -> Enqueued {
        let mut written = Vec::new();
        let r = self.q.enqueue(bytes.to_vec(), lone_esc, watch_id, backlog, &mut self.timers, self.now, &mut written);
        self.take(written);
        r
    }

    fn consumed(&mut self) {
        self.q.on_consumed(&mut self.timers, self.now);
    }

    /// `clock.tick(ms)`: every timer due on the way fires at its time.
    fn tick(&mut self, ms: u64) {
        let target = self.now.after(ms);
        while let Some(due) = self.timers.next_due().filter(|&d| d <= target) {
            self.now = due;
            let Some((_, timer)) = self.timers.pop_due(due) else { break };
            let mut written = Vec::new();
            if self.q.on_timer(timer, &mut self.timers, self.now, &mut written) {
                self.expired += 1;
            }
            self.take(written);
        }
        self.now = target;
    }
}

#[test]
fn writes_pass_straight_through_and_count_written_total_and_watch_ends_are_reported() {
    let mut s = Setup::new(1_048_576);
    s.enqueue(b"abc", false, 7, 0);
    s.enqueue(b"de", false, 0, 0);
    assert_eq!(s.out, ["abc", "de"]);
    assert_eq!(s.q.written_total(), 5);
    assert_eq!(s.written, [(7, 3, false), (0, 5, false)]);
}

#[test]
fn after_a_lone_esc_later_writes_wait_for_it_to_be_read_and_60_ms_more() {
    let mut s = Setup::new(1_048_576);
    s.enqueue(b"\x1b", true, 0, 0);
    s.enqueue(b"[122;5u", false, 0, 0);
    s.enqueue(b"\x1b[?1;2c", false, 0, 0);
    assert_eq!(s.out, ["\x1b"]);
    s.tick(500);
    assert_eq!(s.out, ["\x1b"]);
    s.consumed();
    s.tick(59);
    assert_eq!(s.out, ["\x1b"]);
    s.tick(1);
    assert_eq!(s.out, ["\x1b", "[122;5u", "\x1b[?1;2c"]);
    assert_eq!(s.expired, 0);
}

#[test]
fn an_unread_esc_is_held_at_most_1500_ms_and_then_it_is_reported() {
    let mut s = Setup::new(1_048_576);
    s.enqueue(b"\x1b", true, 0, 0);
    s.enqueue(b"x", false, 0, 0);
    s.tick(1499);
    assert_eq!(s.out, ["\x1b"]);
    s.tick(1);
    assert_eq!(s.out, ["\x1b", "x"]);
    assert_eq!(s.expired, 1);
}

#[test]
fn overflow_drops_everything_queued_and_says_so_so_the_pty_backlog_is_dropped_too() {
    let mut s = Setup::new(10);
    assert_eq!(s.enqueue(b"\x1b", true, 0, 0), Enqueued::Queued);
    assert_eq!(s.enqueue(b"12345678", false, 0, 0), Enqueued::Queued);
    assert_eq!(s.enqueue(b"abc", false, 0, 0), Enqueued::Overflow);
    assert_eq!(s.q.queued_bytes(), 0);
    s.consumed();
    s.tick(100);
    assert_eq!(s.out, ["\x1b"], "nothing stale is replayed");
}

#[test]
fn the_ptys_own_backlog_counts_toward_the_cap() {
    let mut s = Setup::new(10);
    assert_eq!(s.enqueue(b"abc", false, 0, 8), Enqueued::Overflow);
}
