//! `test/unit/procinfo.test.js`, and the parts of `test/unit/platform-seam.test.js` that test the surface rather than the
//! source: these hold on every platform.

mod common;

use std::time::Duration;

use common::{Started, wait_for};
use nmux_platform::{
    CAPABILITIES, ProcState, argv_visible_to_others, boot_id, ctime_utc, is_same_process, iso_utc, list_pids,
    list_processes, machine_id, pgid, pid, ppid, proc_sid, proc_start, proc_state, read_argv, read_environ,
    same_proc_start, spawn_detached,
};

#[test]
fn proc_start_pgid_and_proc_state_for_our_own_process() {
    let start = proc_start(pid()).expect("our own process has a start time");
    assert_ne!(start, "");
    assert_eq!(proc_state(pid()), ProcState::Alive);
    assert!(pgid(pid()).is_some());
    assert!(is_same_process(pid(), &start));
    assert!(!is_same_process(pid(), "1"));
    assert!(!is_same_process(pid(), ""));
}

#[test]
fn proc_sid_is_positive_for_our_own_process() {
    assert!(proc_sid(pid()).is_some_and(|sid| sid > 0));
}

#[test]
fn unknown_or_invalid_pids_are_gone_or_none() {
    assert_eq!(proc_start(1 << 30), None);
    assert_eq!(proc_state(1 << 30), ProcState::Gone);
    assert_eq!(pgid(-5), None);
    assert_eq!(proc_sid(-5), None);
    assert_eq!(read_environ(0), None);
    assert_eq!(read_argv(0), None);
}

#[test]
fn a_reaped_child_is_gone() {
    let mut child = Started::new(spawn_detached(&["/bin/sleep".into(), "30".into()], "/".as_ref()).unwrap());
    assert!(wait_for(Duration::from_secs(5), || proc_sid(child.pid) == Some(child.pid)));
    assert_eq!(proc_state(child.pid), ProcState::Alive);
    assert_eq!(pgid(child.pid), Some(child.pid), "a detached child leads its own process group");
    assert_eq!(proc_sid(child.pid), Some(child.pid), "a detached child is its own session leader");
    child.stop();
    assert_eq!(proc_state(child.pid), ProcState::Gone, "it was collected, so it is not a zombie");
}

#[test]
fn zombie_state_is_reported_while_unreaped() {
    // A shell that starts a background child and does not wait for it: the child stays a zombie until the shell does.
    let sh = Started::new(
        spawn_detached(&["/bin/sh".into(), "-c".into(), "sleep 0.05 & exec sleep 2".into()], "/".as_ref()).unwrap(),
    );
    let seen = wait_for(Duration::from_millis(1500), || {
        list_pids().into_iter().any(|p| {
            p != sh.pid
                && proc_state(p) == ProcState::Zombie
                && (!CAPABILITIES.reports_zombie_parent || ppid(p) == Some(sh.pid))
        })
    });
    assert!(seen, "a zombie child of the exec-ed sleep");
}

#[test]
fn boot_id_and_machine_id_are_stable_non_empty_strings() {
    let boot = boot_id().unwrap();
    assert_ne!(boot.trim(), "");
    assert_eq!(boot_id().unwrap(), boot);
    let machine = machine_id().unwrap();
    assert_ne!(machine.trim(), "");
    assert_eq!(machine_id().unwrap(), machine);
}

#[test]
fn list_pids_includes_ourselves() {
    assert!(list_pids().contains(&pid()));
}

#[test]
fn read_argv_is_none_where_unsupported_and_the_arguments_otherwise() {
    let child =
        Started::new(spawn_detached(&["/bin/sh".into(), "-c".into(), "exec sleep 30".into()], "/".as_ref()).unwrap());
    assert!(wait_for(Duration::from_secs(5), || read_argv(child.pid)
        .is_none_or(|a| a.first().is_some_and(|a| a == "sleep"))));
}

#[test]
fn proc_start_round_trips_through_the_string_comparison_callers_make() {
    let live = proc_start(pid()).unwrap();
    assert!(same_proc_start(&live, &live));
    assert!(!same_proc_start(&live, "a different start"));
}

#[test]
fn the_surface_answers_plausibly_for_our_own_process() {
    assert_ne!(CAPABILITIES.proc_source, "");
    assert_eq!(proc_start(1 << 30), None);
    assert_eq!(pgid(1 << 30), None);
    assert!(!is_same_process(pid(), "definitely-not-the-start-time"));
    let _: bool = argv_visible_to_others(None);
}

#[test]
fn list_processes_lists_this_process_with_its_parent_and_command_line() {
    let me = list_processes().into_iter().find(|p| p.pid == pid()).expect("this process is listed");
    assert_eq!(me.ppid, i32::try_from(std::os::unix::process::parent_id()).ok());
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy().into_owned();
    assert!(me.argv.is_some_and(|argv| argv.contains(&name)));
}

#[test]
fn ctime_is_utc_with_a_space_padded_day() {
    // Date.UTC(2026, 9, 5, 6, 41, 43) and Date.UTC(2026, 8, 21, 1, 13, 3)
    assert_eq!(ctime_utc(1_791_182_503_000), "Mon Oct  5 06:41:43 2026");
    assert_eq!(ctime_utc(1_789_953_183_000), "Mon Sep 21 01:13:03 2026");
    assert_eq!(ctime_utc(0), "Thu Jan  1 00:00:00 1970");
    assert_eq!(ctime_utc(-1000), "Wed Dec 31 23:59:59 1969");
}

#[test]
fn iso_is_what_to_iso_string_says() {
    assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(iso_utc(1_793_570_400_123), "2026-11-01T22:00:00.123Z");
    assert_eq!(iso_utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
    assert_eq!(iso_utc(-1), "1969-12-31T23:59:59.999Z");
    assert_eq!(iso_utc(253_402_300_800_000), "+010000-01-01T00:00:00.000Z");
}
