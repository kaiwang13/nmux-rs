//! `test/unit/native.test.js`: what `ttyctl.c` answered, on ptys started the way the holder starts them. The flock test is
//! in `locks.rs`.

mod common;

use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use common::{OnPty, TempDir, wait_for};
use nmux_platform::{CAPABILITIES, Lflags, inq, lflag, open_slave, peer_uid, pgid, tcgetpgrp, uid};

#[test]
fn lflag_reports_cooked_mode_for_a_fresh_shell_pty() {
    let p = OnPty::shell("echo ready; exec sleep 5");
    assert_eq!(lflag(p.spawned.master.as_fd()).unwrap(), Lflags { icanon: true, isig: true, echo: true });
}

#[test]
fn lflag_reports_raw_mode_after_stty_raw_minus_echo() {
    let p = OnPty::shell("stty raw -echo && echo ready && exec sleep 5");
    assert_eq!(lflag(p.spawned.master.as_fd()).unwrap(), Lflags { icanon: false, isig: false, echo: false });
}

#[test]
fn inq_counts_unread_input_on_the_slave() {
    let p = OnPty::shell("stty raw -echo && echo ready && exec sleep 5");
    let slave = open_slave(&p.spawned.pts_name).unwrap();
    assert_eq!(inq(slave.as_fd()).unwrap(), 0);
    p.write(b"hello");
    assert!(
        wait_for(Duration::from_secs(2), || inq(slave.as_fd()).unwrap() == 5),
        "slave inq {}",
        inq(slave.as_fd()).unwrap()
    );
    // The master has no line discipline on macOS and counts the bytes too; on Linux it reads 0 by design. The holder only
    // asks the slave.
    let master = inq(p.spawned.master.as_fd()).unwrap();
    assert!(master == 0 || master == 5, "{master}");
}

#[test]
fn tcgetpgrp_on_the_master_is_the_session_leader_childs_group() {
    let p = OnPty::shell("echo ready; exec sleep 5");
    assert_eq!(pgid(p.spawned.pid), Some(p.spawned.pid), "the child leads its own process group");
    assert_eq!(tcgetpgrp(p.spawned.master.as_fd()).unwrap(), p.spawned.pid);
}

#[test]
fn tcgetpgrp_differs_from_the_leader_while_a_job_controlled_child_has_the_terminal() {
    let p = OnPty::shell("set -m; echo ready; sleep 5; echo done");
    let master = p.spawned.master.as_fd();
    assert!(
        wait_for(Duration::from_secs(2), || tcgetpgrp(master).unwrap() != p.spawned.pid),
        "the foreground never changed"
    );
    let fg = tcgetpgrp(master).unwrap();
    assert_ne!(fg, p.spawned.pid);
    // The job's own group, a grandchild of this test, ends before the shell is collected.
    let group = rustix::process::Pid::from_raw(fg).unwrap();
    rustix::process::kill_process_group(group, rustix::process::Signal::TERM).unwrap();
}

#[test]
fn open_slave_refuses_a_path_that_is_no_pty_slave() {
    for path in ["/etc/passwd", "/dev/pts/", "/dev/ttys", "", "/dev/null"] {
        assert_eq!(open_slave(path).unwrap_err().kind(), std::io::ErrorKind::InvalidInput, "{path}");
    }
}

#[test]
fn peer_uid_on_a_connected_unix_socket_is_our_uid() {
    let dir = TempDir::new("nmuxt-");
    let path = dir.path().join("s.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let _client = UnixStream::connect(&path).unwrap();
    let (server, _) = listener.accept().unwrap();
    assert_eq!(peer_uid(server.as_fd()).unwrap(), uid());
}

#[test]
fn a_hangup_on_master_close_is_what_the_capability_says() {
    let mut p = OnPty::shell("trap 'echo hup > /dev/null; exit 7' HUP; echo ready; while :; do sleep 0.05; done");
    let pid = p.spawned.pid;
    drop(std::mem::replace(&mut p.spawned.master, rustix::io::dup(std::io::stdin().as_fd()).unwrap()));
    let exited = wait_for(Duration::from_secs(3), || nmux_platform::proc_state(pid) != nmux_platform::ProcState::Alive);
    assert_eq!(exited, CAPABILITIES.hangup_on_master_close);
}
