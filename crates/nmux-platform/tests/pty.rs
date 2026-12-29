//! Starting a program on a pty as node-pty did: what the program sees, and what is seen of it when it cannot start.

mod common;

use std::fs;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use common::{OnPty, TempDir};
use nmux_platform::{open_slave, proc_sid, set_winsize, tty_opened};

const PATH: &str = "PATH=/usr/bin:/bin";

fn exit_code(status: Option<rustix::process::WaitStatus>) -> Option<i32> {
    status.and_then(rustix::process::WaitStatus::exit_status)
}

#[test]
fn the_program_gets_its_arguments_environment_directory_and_size() {
    let script = "echo \"[$A|${HOME-none}|$(pwd)|$#|$1]\"; stty size; tty";
    let mut p = OnPty::sized(&["/bin/sh", "-c", script, "zero", "one"], &["A=1", PATH], "/tmp", 100, 30);
    assert!(p.read_to_end(Duration::from_secs(5)), "{}", p.text());
    let text = p.text();
    // pwd, with no PWD to go by, says where the directory really is: /private/tmp on macOS
    let tmp = fs::canonicalize("/tmp").unwrap();
    let want = format!("[1|none|{}|1|one]", tmp.display());
    assert!(text.contains(&want), "only the environment it is given: {text}");
    assert!(text.contains("30 100"), "{text}");
    assert!(text.contains(&p.spawned.pts_name), "the pty is its terminal: {text}");
    assert_eq!(exit_code(p.wait()), Some(0));
}

#[test]
fn a_terminal_is_the_same_one_however_much_is_written_to_it() {
    let p = OnPty::shell("echo ready; exec sleep 9");
    let tty = p.spawned.pts_name.clone();
    let slave = open_slave(&tty).unwrap();
    let before = tty_opened(&tty);
    assert!(before.is_some());
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(400));
        rustix::io::write(&slave, b"more\r\n").unwrap();
        assert_eq!(tty_opened(&tty), before);
    }
}

#[test]
fn it_leads_a_session_of_its_own() {
    let p = OnPty::shell("echo ready; exec sleep 5");
    assert_eq!(proc_sid(p.spawned.pid), Some(p.spawned.pid));
}

#[test]
fn a_size_of_zero_is_node_ptys_default() {
    let mut p = OnPty::sized(&["/bin/sh", "-c", "stty size"], &[PATH], "/", 0, 0);
    assert!(p.read_to_end(Duration::from_secs(5)));
    assert!(p.text().contains("24 80"), "{}", p.text());
}

#[test]
fn the_terminal_has_node_ptys_modes() {
    let mut p = OnPty::start(&["/bin/sh", "-c", "stty -a"], &[PATH], "/");
    assert!(p.read_to_end(Duration::from_secs(5)));
    let text = p.text();
    for mode in
        ["38400", "ixany", "imaxbel", "iutf8", "brkint", "icrnl", "onlcr", "echoctl", "echoke", "-ixoff", "hupcl"]
    {
        assert!(
            text.split(|c: char| c.is_whitespace() || c == ';').any(|w| w == mode || w.contains(mode)),
            "{mode}: {text}"
        );
    }
    assert!(text.contains("intr = ^C"), "{text}");
}

#[test]
fn a_program_that_is_not_there_exits_with_1_and_on_linux_says_why() {
    let mut p = OnPty::start(&["nmux-surely-not-a-program"], &[PATH], "/");
    p.read_to_end(Duration::from_secs(5));
    assert_eq!(exit_code(p.wait()), Some(1));
    #[cfg(target_os = "linux")]
    assert_eq!(p.text(), "execvp(3) failed.: No such file or directory\r\n");
}

#[test]
fn a_directory_that_is_not_there_exits_with_1_and_on_linux_says_why() {
    let mut p = OnPty::start(&["/bin/echo", "never"], &[PATH], "/nonexistent/nmux-dir");
    p.read_to_end(Duration::from_secs(5));
    assert_eq!(exit_code(p.wait()), Some(1));
    #[cfg(target_os = "linux")]
    assert_eq!(p.text(), "chdir(2) failed.: No such file or directory\r\n");
}

#[test]
fn the_program_is_found_on_the_path_it_is_given_and_a_script_without_a_shebang_runs_in_sh() {
    let dir = TempDir::new("nmuxt-");
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let script = bin.join("hello-nmux");
    fs::write(&script, "echo \"hello from $0 with $1\"\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("PATH=/nonexistent:{}:/usr/bin:/bin", bin.display());
    let mut p = OnPty::start(&["hello-nmux", "arg"], &[&path], "/");
    assert!(p.read_to_end(Duration::from_secs(5)));
    assert!(p.text().contains(&format!("hello from {} with arg", script.display())), "{}", p.text());
    assert_eq!(exit_code(p.wait()), Some(0));
}

#[test]
fn an_empty_path_entry_is_the_starting_directory() {
    let dir = TempDir::new("nmuxt-");
    let script = dir.path().join("here-nmux");
    fs::write(&script, "#!/bin/sh\necho found-here\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let cwd = dir.path().to_string_lossy().into_owned();
    let mut p = OnPty::start(&["here-nmux"], &["PATH=/usr/bin::/bin"], &cwd);
    assert!(p.read_to_end(Duration::from_secs(5)));
    assert!(p.text().contains("found-here"), "{}", p.text());
}

#[test]
fn a_resize_reaches_the_program() {
    let mut p = OnPty::shell("echo ready; read x; stty size; exec sleep 5");
    set_winsize(p.spawned.master.as_fd(), 132, 43).unwrap();
    p.write(b"go\r");
    assert!(p.read_until(b"43 132", Duration::from_secs(5)), "{}", p.text());
}

#[cfg(target_os = "linux")]
#[test]
fn signals_are_at_their_defaults_and_no_master_is_inherited() {
    let mut first = OnPty::shell("echo ready; exec sleep 5");
    let mut p = OnPty::start(
        &["/bin/sh", "-c", "grep -E '^Sig(Ign|Blk)' /proc/self/status; ls -l /proc/self/fd"],
        &[PATH],
        "/",
    );
    assert!(p.read_to_end(Duration::from_secs(5)));
    let text = p.text();
    // glibc keeps two real-time signals for itself and refuses to change them, for node-pty as here: only the ones it lets
    // a program change are checked.
    let ignored = text.lines().find_map(|l| l.strip_prefix("SigIgn:\t")).and_then(|h| u64::from_str_radix(h, 16).ok());
    assert_eq!(ignored.map(|mask| mask & 0x7fff_ffff), Some(0), "nothing ignored, SIGPIPE included: {text}");
    assert!(text.contains("SigBlk:\t0000000000000000"), "nothing blocked: {text}");
    assert!(!text.contains("ptmx"), "no master, its own or another's: {text}");
    first.read_until(b"never", Duration::from_millis(1));
}
