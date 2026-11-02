//! What the tests share: a temporary directory that goes away, and processes that are stopped and collected whatever
//! happens, so that no test leaves one behind.

#![allow(dead_code)]

use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nmux_platform::{PtyCommand, Signal, Spawned, kill, spawn_pty};
use rustix::process::{Pid, WaitOptions};

/// A directory under /tmp, removed when dropped. /tmp is local, unlike the repository.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        let base = std::env::temp_dir();
        for n in 0..1000u32 {
            let dir = base.join(format!("{prefix}{}-{n}", std::process::id()));
            if std::fs::create_dir(&dir).is_ok() {
                return Self(dir);
            }
        }
        panic!("no temporary directory");
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Waits for this child of ours, and only this one: tests run side by side, and must not collect each other's.
pub fn wait_pid(pid: i32, within: Duration) -> Option<rustix::process::WaitStatus> {
    let pid = Pid::from_raw(pid)?;
    let deadline = Instant::now() + within;
    loop {
        match rustix::process::waitpid(Some(pid), WaitOptions::NOHANG) {
            Ok(Some((_, status))) => return Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => return None,
        }
    }
}

/// A child this test started, with SIGTERM and a wait on drop if it is still there.
pub struct Started {
    pub pid: i32,
    pub done: bool,
}

impl Started {
    pub fn new(pid: i32) -> Self {
        Self { pid, done: false }
    }

    /// SIGTERM, then collect it.
    pub fn stop(&mut self) -> Option<rustix::process::WaitStatus> {
        if self.done {
            return None;
        }
        let _ = kill(self.pid, Signal::Term);
        self.done = true;
        wait_pid(self.pid, Duration::from_secs(10))
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A child started with `std::process::Command`: SIGTERM and a wait on drop.
pub struct CommandChild(pub std::process::Child);

impl CommandChild {
    pub fn pid(&self) -> i32 {
        i32::try_from(self.0.id()).expect("pid")
    }

    pub fn stop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = kill(self.pid(), Signal::Term);
        }
        let _ = self.0.wait();
    }
}

impl Drop for CommandChild {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A program on a pty, with everything it printed so far.
pub struct OnPty {
    pub spawned: Spawned,
    pub child: Started,
    pub out: Vec<u8>,
}

impl OnPty {
    pub fn start(argv: &[&str], env: &[&str], cwd: &str) -> Self {
        Self::sized(argv, env, cwd, 80, 24)
    }

    pub fn sized(argv: &[&str], env: &[&str], cwd: &str, cols: u32, rows: u32) -> Self {
        let argv: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        let env: Vec<String> = env.iter().map(|s| (*s).to_owned()).collect();
        let spawned = spawn_pty(&PtyCommand { argv: &argv, env: &env, cwd, cols, rows }).expect("spawn");
        let child = Started::new(spawned.pid);
        Self { spawned, child, out: Vec::new() }
    }

    /// A shell running `script` on a fresh pty, once it has printed `ready`.
    pub fn shell(script: &str) -> Self {
        let mut p = Self::start(&["/bin/sh", "-c", script], &["PATH=/usr/bin:/bin"], "/tmp");
        assert!(p.read_until(b"ready", Duration::from_secs(5)), "{}", String::from_utf8_lossy(&p.out));
        p
    }

    /// Reads until `marker` has been printed, and says whether it was. False also when the pty closed first.
    pub fn read_until(&mut self, marker: &[u8], within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while !self.out.windows(marker.len()).any(|w| w == marker) {
            if Instant::now() >= deadline || !self.read_some(deadline) {
                return false;
            }
        }
        true
    }

    /// Reads until the pty says nobody holds its slave any more, and says whether it did.
    pub fn read_to_end(&mut self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while self.read_some(deadline) {
            if Instant::now() >= deadline {
                return false;
            }
        }
        true
    }

    /// One read, waiting until `deadline` for something to read. False when the pty is closed.
    fn read_some(&mut self, deadline: Instant) -> bool {
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(50));
        let mut fds = [rustix::event::PollFd::new(&self.spawned.master, rustix::event::PollFlags::IN)];
        let _ = rustix::event::poll(&mut fds, rustix::event::Timespec::try_from(wait).ok().as_ref());
        let mut buf = [0u8; 4096];
        match rustix::io::read(self.spawned.master.as_fd(), &mut buf) {
            Ok(0) => false,
            Ok(n) => {
                self.out.extend_from_slice(&buf[..n]);
                true
            }
            Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => true,
            Err(_) => false,
        }
    }

    pub fn write(&self, bytes: &[u8]) {
        rustix::io::write(&self.spawned.master, bytes).expect("write");
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }

    /// Waits for it to exit by itself.
    pub fn wait(&mut self) -> Option<rustix::process::WaitStatus> {
        self.child.done = true;
        wait_pid(self.spawned.pid, Duration::from_secs(10))
    }
}

/// Polls `cond` for up to `within`.
pub fn wait_for(within: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + within;
    while !cond() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}
