//! `test/unit/arbiter.test.js`.

use nmux_io::Time;
use nmux_server::clients::arbiter::{Arbiter, Seat};
use nmux_server::config::SizeConfig;
use nmux_server::output::Phase;
use nmux_wire::Size;

/// The policy these tests are about, rather than the defaults of the day.
fn policy() -> SizeConfig {
    SizeConfig {
        floor_cols: 50,
        hard_min_cols: 40,
        floor_rows: 15,
        max_cols: 240,
        max_rows: 150,
        shrink_debounce_ms: 100,
        shrink_max_wait_ms: 400,
        grow_debounce_ms: 2000,
        grow_min_cols: 4,
        grow_min_rows: 2,
        ..SizeConfig::default()
    }
}

struct Setup {
    arb: Arbiter,
    seats: Vec<Seat>,
    pty: Size,
    now: Time,
    applied: Vec<(u64, u32, u32)>,
}

fn seat(cols: u32, rows: u32) -> Seat {
    Seat { cols, rows, phase: Phase::Live, stalled: false, unresponsive: false, shrink: false, view: false }
}

impl Setup {
    fn new(cols: u32, rows: u32) -> Self {
        Self {
            arb: Arbiter::new(policy()),
            seats: Vec::new(),
            pty: Size { cols, rows },
            now: Time::ZERO,
            applied: Vec::new(),
        }
    }

    fn changed(&mut self) {
        self.arb.on_change(self.now, &self.seats, self.pty);
    }

    fn add(&mut self, s: Seat) -> usize {
        self.seats.push(s);
        self.changed();
        self.seats.len() - 1
    }

    fn tick(&mut self, ms: u64) {
        let end = self.now.after(ms);
        while let Some(due) = self.arb.deadline().filter(|&d| d <= end) {
            self.now = due;
            if let Some(size) = self.arb.on_time(self.now, &self.seats, self.pty) {
                self.applied.push((self.now.ms(), size.cols, size.rows));
                self.pty = size;
                self.changed();
            }
        }
        self.now = end;
    }

    fn desired(&self) -> Option<Size> {
        self.arb.desired(&self.seats)
    }
}

#[test]
fn zero_clients_want_nothing_and_nothing_is_ever_applied() {
    let mut s = Setup::new(120, 40);
    assert_eq!(s.desired(), None);
    s.changed();
    s.tick(10_000);
    assert_eq!(s.applied, []);
}

#[test]
fn a_narrower_join_shrinks_after_100_ms_with_one_resize_for_both_dimensions() {
    let mut s = Setup::new(120, 40);
    s.add(seat(100, 30));
    s.tick(99);
    assert_eq!(s.applied, []);
    s.tick(1);
    assert_eq!(s.applied, [(100, 100, 30)]);
}

#[test]
fn a_shrink_storm_applies_once_at_most_400_ms_after_it_started() {
    let mut s = Setup::new(120, 40);
    let c = s.add(seat(118, 40));
    for i in 1..=20 {
        s.tick(30);
        s.seats[c].cols = 118 - i;
        s.changed();
    }
    assert_eq!(s.applied.len(), 1);
    assert!(s.applied[0].0 <= 400);
    s.tick(2000);
    assert_eq!(s.applied.last().unwrap().1, 98);
}

#[test]
fn a_grow_waits_2_s_and_ignores_less_than_4_cols_and_2_rows() {
    let mut s = Setup::new(100, 30);
    let c = s.add(seat(103, 31));
    s.tick(5000);
    assert_eq!(s.applied, []);
    s.seats[c].cols = 110;
    s.seats[c].rows = 34;
    s.changed();
    s.tick(1999);
    assert_eq!(s.applied, []);
    s.tick(1);
    assert_eq!(s.applied, [(7000, 110, 34)]);
}

#[test]
fn changing_back_before_the_timer_fires_cancels_it() {
    let mut s = Setup::new(100, 30);
    let c = s.add(seat(120, 30));
    s.tick(1000);
    s.seats[c].cols = 100;
    s.changed();
    s.tick(5000);
    assert_eq!(s.applied, []);
}

#[test]
fn floors_and_the_largest() {
    let mut s = Setup::new(120, 40);
    s.add(seat(44, 10));
    assert_eq!(s.desired(), Some(Size { cols: 50, rows: 15 }));
    s.seats[0].shrink = true;
    assert_eq!(s.desired(), Some(Size { cols: 44, rows: 15 }));
    s.seats[0].cols = 30;
    assert_eq!(s.desired(), Some(Size { cols: 40, rows: 15 }));
    s.seats[0].cols = 500;
    s.seats[0].rows = 500;
    assert_eq!(s.desired(), Some(Size { cols: 240, rows: 150 }));
}

#[test]
fn stalled_unresponsive_and_paused_clients_do_not_count() {
    let mut s = Setup::new(120, 40);
    s.add(seat(120, 40));
    let narrow = s.add(seat(80, 40));
    let cols = |s: &Setup| s.desired().unwrap().cols;
    assert_eq!(cols(&s), 80);
    s.seats[narrow].stalled = true;
    assert_eq!(cols(&s), 120);
    s.seats[narrow].stalled = false;
    s.seats[narrow].unresponsive = true;
    assert_eq!(cols(&s), 120);
    s.seats[narrow].unresponsive = false;
    s.seats[narrow].phase = Phase::Paused;
    assert_eq!(cols(&s), 120);
    s.seats[narrow].phase = Phase::Joining;
    assert_eq!(cols(&s), 80);
}

#[test]
fn rows_shrink_now_and_columns_grow_only_when_their_own_wait_is_over() {
    let mut s = Setup::new(80, 60);
    s.add(seat(80, 60));
    s.tick(5000);
    assert_eq!(s.applied, []);
    s.add(seat(160, 30)); // joins: the rows shrink to 30, after the wait
    s.tick(50);
    s.seats.remove(0); // leaves: what is wanted is now 160x30
    s.changed();
    s.tick(100);
    assert_eq!(s.applied, [(5150, 80, 30)], "the shrink carries rows only");
    s.tick(1899);
    assert_eq!(s.applied.len(), 1);
    s.tick(1);
    assert_eq!(s.applied.last(), Some(&(7050, 160, 30)), "the columns grow 2 s after the leave");
    assert_eq!(s.applied.len(), 2);
}

#[test]
fn dispose_cancels_everything() {
    let mut s = Setup::new(120, 40);
    s.add(seat(100, 30));
    s.arb.dispose();
    s.tick(1000);
    assert_eq!(s.applied, []);
}
