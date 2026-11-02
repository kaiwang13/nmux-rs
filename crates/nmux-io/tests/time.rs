//! The deadline heap: what `createFakeClock` was to the Node tests, as a plain data structure.

use nmux_io::{Now, Time, Timers};

#[test]
fn timers_fire_by_deadline_and_those_due_together_in_the_order_they_were_set() {
    let mut t = Timers::new();
    let now = Time::from_ms(1000);
    t.set(now, 30, "c");
    t.set(now, 10, "a");
    t.set(now, 30, "d");
    t.set(now, 20, "b");
    assert_eq!(t.next_due(), Some(Time::from_ms(1010)));
    assert_eq!(t.pop_due(Time::from_ms(1009)), None);
    let fired: Vec<_> = std::iter::from_fn(|| t.pop_due(Time::from_ms(1030)).map(|(_, k)| k)).collect();
    assert_eq!(fired, ["a", "b", "c", "d"]);
    assert!(t.is_empty());
    assert_eq!(t.next_due(), None);
}

#[test]
fn a_cancelled_timer_never_fires_and_gives_its_key_back_once() {
    let mut t = Timers::new();
    let a = t.set(Time::ZERO, 5, 1);
    let b = t.set(Time::ZERO, 5, 2);
    assert!(t.is_set(a));
    assert_eq!(t.cancel(a), Some(1));
    assert_eq!(t.cancel(a), None);
    assert!(!t.is_set(a));
    assert_eq!(t.next_due(), Some(Time::from_ms(5)));
    assert_eq!(t.pop_due(Time::from_ms(5)), Some((b, 2)));
    assert_eq!(t.cancel(b), None, "a timer that fired is not cancelled");
}

#[test]
fn many_cancelled_far_deadlines_do_not_pile_up() {
    let mut t = Timers::new();
    let keep = t.set(Time::ZERO, 1, ());
    for _ in 0..100_000 {
        let id = t.set(Time::ZERO, 600_000, ());
        t.cancel(id);
    }
    assert_eq!(t.len(), 1);
    assert!(t.is_set(keep));
    // The heap itself is private; what shows is that the deadline is still right and nothing else comes out.
    assert_eq!(t.next_due(), Some(Time::from_ms(1)));
    assert!(t.pop_due(Time::from_ms(600_000)).is_some());
    assert!(t.pop_due(Time::from_ms(600_000)).is_none());
}

#[test]
fn time_saturates_rather_than_wrapping() {
    assert_eq!(Time::from_ms(5).since(Time::from_ms(9)), 0);
    assert_eq!(Time::from_ms(u64::MAX).after(1), Time::from_ms(u64::MAX));
    let now = Now { time: Time::from_ms(10), wall_ms: 1000 };
    assert_eq!(now.after(5), Now { time: Time::from_ms(15), wall_ms: 1005 });
}
