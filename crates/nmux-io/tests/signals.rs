//! Signals on the reactor: what libuv's signal handling did for Node. One test only: a process catches its signals once.

use std::time::{Duration, Instant};

use nmux_io::{Reactor, Time};
use nmux_platform::{Signal, kill, pid};

#[test]
fn a_caught_signal_wakes_the_reactor_and_does_nothing_else() {
    let mut reactor = Reactor::new().unwrap();
    reactor.catch_signals(&[Signal::Winch, Signal::Hup]).unwrap();
    // This process's own signals: SIGWINCH and SIGHUP would otherwise be ignored and end it.
    kill(pid(), Signal::Winch).unwrap();
    kill(pid(), Signal::Hup).unwrap();
    kill(pid(), Signal::Winch).unwrap();
    let mut caught = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while caught.len() < 2 && Instant::now() < deadline {
        reactor.wait(Some(reactor.now().time.after(100))).unwrap();
        caught.extend(reactor.take_signals());
        caught.dedup();
    }
    assert!(caught.contains(&Signal::Winch) && caught.contains(&Signal::Hup), "{caught:?}");
    assert!(reactor.catch_signals(&[Signal::Int]).is_err(), "one self-pipe per process");
}

#[test]
fn a_wait_with_a_deadline_returns_by_it() {
    let mut reactor = Reactor::new().unwrap();
    let started = Instant::now();
    let due = reactor.now().time.after(30);
    reactor.wait(Some(due)).unwrap();
    assert!(started.elapsed() >= Duration::from_millis(25), "{:?}", started.elapsed());
    assert_eq!(reactor.ready(), &[]);
    reactor.wait(Some(Time::ZERO)).unwrap();
}
