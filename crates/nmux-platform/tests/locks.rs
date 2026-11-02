//! `test/unit/locks.test.js`, and the flock part of `test/unit/native.test.js`.

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::{CommandChild, TempDir};
use nmux_platform::{flock, is_locked, try_lock};

/// These tests run on threads of one process, and one of them forks. Until the child execs it holds a copy of every open
/// file description, so a lock another test has just released would still be held for that moment. They take turns.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn try_lock_creates_the_file_0600_is_exclusive_and_release_frees_it() {
    let _turn = serial();
    let dir = TempDir::new("nmuxt-");
    let file = dir.path().join("sessiond.lock");
    assert!(!is_locked(&file).unwrap(), "a missing file is not locked");
    let mut a = try_lock(&file).unwrap().expect("locked");
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
    assert!(is_locked(&file).unwrap());
    assert!(try_lock(&file).unwrap().is_none(), "a second open file description cannot lock");
    a.release();
    a.release();
    assert!(!is_locked(&file).unwrap());
    let b = try_lock(&file).unwrap().expect("locked again");
    drop(b);
    assert!(!is_locked(&file).unwrap(), "dropping a lock releases it");
}

/// Run as a child of the test below, by the test binary itself: holds the lock in `NMUX_TEST_HOLD_LOCK` until SIGTERM.
#[test]
fn hold_a_lock_when_asked_to() {
    let Some(file) = std::env::var_os("NMUX_TEST_HOLD_LOCK") else { return };
    let lock = try_lock(std::path::Path::new(&file)).unwrap();
    println!("{}", if lock.is_some() { "locked" } else { "busy" });
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn a_lock_held_by_another_process_is_seen_and_dies_with_that_process() {
    let _turn = serial();
    let dir = TempDir::new("nmuxt-");
    let file = dir.path().join("holder.lock");
    let mut child = CommandChild(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "hold_a_lock_when_asked_to", "--nocapture", "--test-threads=1"])
            .env("NMUX_TEST_HOLD_LOCK", &file)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut first = String::new();
    let mut out = BufReader::new(child.0.stdout.take().unwrap());
    while !first.contains("locked") && !first.contains("busy") {
        first.clear();
        assert!(out.read_line(&mut first).unwrap() > 0, "the child said nothing");
    }
    assert!(first.trim().ends_with("locked"), "{first}");
    assert!(is_locked(&file).unwrap());
    assert!(try_lock(&file).unwrap().is_none());
    child.stop();
    assert!(!is_locked(&file).unwrap());
    assert!(try_lock(&file).unwrap().is_some());
}

#[test]
fn flock_is_exclusive_across_two_open_file_descriptions() {
    let _turn = serial();
    let dir = TempDir::new("nmuxt-");
    let file = dir.path().join("x.lock");
    let a = fs::File::create(&file).unwrap();
    let b = fs::File::open(&file).unwrap();
    assert!(flock(a.as_fd(), true, true).unwrap());
    assert!(!flock(b.as_fd(), true, true).unwrap());
    assert!(!flock(b.as_fd(), false, true).unwrap());
    drop(a);
    assert!(flock(b.as_fd(), true, true).unwrap());
}
