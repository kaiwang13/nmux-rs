//! `test/unit/platform-linux.test.js`, and the shutdown test of `test/unit/holder-shutdown.test.js`: how Linux is read,
//! which has no meaning elsewhere.

#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::{CommandChild, Started, TempDir, wait_for};
use nmux_platform::{
    OOM_SCORE_ADJ_PATH, ProcState, ShutdownEvidence, argv_visible_to_others, boot_id, hidepid_enabled, machine_id,
    pgid, pid, pid_ns, proc_start, proc_state, read_environ, self_tty, shutdown_corroborated, spawn_detached, tty_of,
};

#[test]
fn proc_start_is_clock_ticks_since_boot_field_22_of_stat() {
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid())).unwrap();
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].trim().split(' ').collect();
    assert_eq!(proc_start(pid()).as_deref(), Some(fields[19]));
}

#[test]
fn a_command_name_holding_spaces_and_parentheses_is_read_right() {
    let dir = TempDir::new("ccst-");
    let exe = dir.path().join("a) b (c");
    fs::copy("/bin/sleep", &exe).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    // Another test's thread may fork while the copy is still open for writing, and its child holds that until it execs:
    // the copy is busy, and cannot be run, for that moment.
    let argv = [exe.to_string_lossy().into_owned(), "30".into()];
    let mut started = spawn_detached(&argv, "/".as_ref());
    for _ in 0..100 {
        match &started {
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error()) => {
                std::thread::sleep(Duration::from_millis(10));
                started = spawn_detached(&argv, "/".as_ref());
            }
            _ => break,
        }
    }
    let child = Started::new(started.unwrap());
    assert!(wait_for(Duration::from_secs(5), || fs::read_to_string(format!("/proc/{}/stat", child.pid))
        .is_ok_and(|s| s.contains("(a) b (c)"))));
    assert_eq!(proc_state(child.pid), ProcState::Alive);
    assert_eq!(pgid(child.pid), Some(child.pid));
    assert!(proc_start(child.pid).is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit())));
}

#[test]
fn read_environ_reads_a_childs_environment() {
    // One exec, and the read that saw it done: while a process execs, the kernel shows an environment that is empty or cut
    // short, and a shell that execs sleep would do that again after the first read.
    let mut command = Command::new("/bin/sleep");
    command.arg("30").env_clear().env("NMUX_ID", "k3f9x2ab").env("A", "b=c");
    let child = CommandChild(command.spawn().unwrap());
    let mut env = None;
    assert!(wait_for(Duration::from_secs(5), || {
        env = read_environ(child.pid()).filter(|env| env.get("NMUX_ID").map(String::as_str) == Some("k3f9x2ab"));
        env.is_some()
    }));
    let env = env.unwrap();
    assert_eq!(env.get("A").map(String::as_str), Some("b=c"), "a value holding = survives the split");
}

#[test]
fn boot_id_is_a_hex_uuid_and_machine_id_is_32_hex_characters() {
    let boot = boot_id().unwrap();
    assert!(boot.len() == 36 && boot.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'), "{boot}");
    let machine = machine_id().unwrap();
    assert!(machine.len() == 32 && machine.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{machine}");
}

#[test]
fn pid_ns_is_the_pid_namespace_inode() {
    let link = fs::read_link("/proc/self/ns/pid").unwrap().to_string_lossy().into_owned();
    let inode = link.split('[').nth(1).and_then(|s| s.strip_suffix(']')).map(str::to_owned);
    assert_eq!(pid_ns(pid()), inode);
}

#[test]
fn tty_of_reads_fd_0_and_does_not_fail() {
    let _ = tty_of(pid());
    let _ = self_tty();
}

#[test]
fn argv_visible_to_others_reads_the_mount_table_through_the_hidepid_parser() {
    let mounts = fs::read_to_string("/proc/mounts").unwrap();
    assert_eq!(argv_visible_to_others(None), !hidepid_enabled(&mounts));
}

#[test]
fn argv_visible_to_others_is_cautious_when_the_mount_table_cannot_be_read() {
    assert!(argv_visible_to_others(Some(Path::new("/nonexistent/nmux-mounts"))));
}

#[test]
fn a_sigterm_is_a_host_shutdown_only_with_independent_evidence() {
    let dir = TempDir::new("ccsu-");
    let script = |name: &str, body: &str| {
        let path = dir.path().join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let running = script("systemctl-running", "#!/bin/sh\necho running\n");
    let stopping = script("systemctl-stopping", "#!/bin/sh\necho stopping\nexit 1\n");
    let scheduled = dir.path().join("scheduled");
    let missing = dir.path().join("missing");
    let ask = |systemctl: &Path| {
        shutdown_corroborated(&ShutdownEvidence { scheduled: &scheduled, systemctl: systemctl.as_os_str() })
    };
    assert!(!ask(&running));
    assert!(ask(&stopping));
    assert!(!ask(&missing));
    fs::write(&scheduled, "").unwrap();
    assert!(ask(&running));
}

#[test]
fn a_systemctl_that_hangs_is_given_two_seconds() {
    let dir = TempDir::new("ccsu-");
    let hangs = dir.path().join("systemctl-hangs");
    fs::write(&hangs, "#!/bin/sh\nexec sleep 30\n").unwrap();
    fs::set_permissions(&hangs, fs::Permissions::from_mode(0o755)).unwrap();
    let scheduled = dir.path().join("scheduled");
    let started = std::time::Instant::now();
    assert!(!shutdown_corroborated(&ShutdownEvidence { scheduled: &scheduled, systemctl: hangs.as_os_str() }));
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}

#[test]
fn the_oom_score_file_is_procs() {
    assert_eq!(OOM_SCORE_ADJ_PATH, Some("/proc/self/oom_score_adj"));
}
