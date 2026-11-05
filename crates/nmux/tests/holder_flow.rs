//! `test/integration/flow.test.js`: flow control against a real holder, this binary's, and a real pty, with the test
//! playing the server.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nmux_io::{FramedConn, Reactor, ReadEnd, Token};
use nmux_platform::{Signal, ensure_runtime, is_locked, kill, uid};
use nmux_wire::{Control, Exit, Frame, Layout, decode_data};
use serde_json::{Value, json};

const RING: usize = 256 * 1024;
const HIGH: usize = 64 * 1024;
const PRINTS: &str = "head -c 8000000 /dev/zero | tr '\\0' x; echo; echo END";

/// A frame from the holder.
enum Got {
    Data(u64, Vec<u8>),
    Control(Box<Control>),
}

/// A holder this test started, and the test as its server.
struct Holder {
    process: Child,
    dir: PathBuf,
    reactor: Reactor,
    conn: FramedConn,
    received: usize,
    end: u64,
    tail: Vec<u8>,
    gaps: Vec<(u64, u64)>,
    exit: Option<Exit>,
    data_after_exit: usize,
    /// Runs of contiguous output: only what lies wholly inside one is a whole line.
    runs: Vec<Vec<u8>>,
    auto_ack: bool,
    hello: bool,
}

impl Holder {
    /// Where a holder of this name keeps its runtime directory.
    fn dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("nmuxf-{}-{name}", std::process::id()))
    }

    fn start(name: &str, script: &str, timers: &Value) -> Self {
        let dir = Self::dir(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        ensure_runtime(&dir, uid()).unwrap();
        let layout = Layout::new(&dir);
        let id = "flow1";
        fs::create_dir_all(layout.session_dir(id).unwrap()).unwrap();
        let mut all = json!({ "noConnMs": 600_000, "flowHighBytes": HIGH });
        for (k, v) in timers.as_object().unwrap() {
            all[k] = v.clone();
        }
        let spec = json!({ "schema": "nmux.holderspec/1", "id": id, "argv": ["/bin/sh", "-c", script],
            "env": { "PATH": std::env::var("PATH").unwrap_or_default() }, "cwd": "/", "cols": 80, "rows": 24, "ringBytes": RING,
            "sessiondCmd": [], "gen": 1, "runtimeDir": dir, "timers": all });
        let spec_file = dir.join("spec.json");
        fs::write(&spec_file, spec.to_string()).unwrap();
        let process = Command::new(env!("CARGO_BIN_EXE_nmux"))
            .arg("__holder")
            .arg("--spec")
            .arg(&spec_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let lock = layout.holder_lock(id).unwrap();
        let sock = layout.pty_sock(id).unwrap();
        let reactor = Reactor::new().unwrap();
        let conn = loop {
            assert!(Instant::now() < deadline, "the holder never listened");
            if is_locked(&lock).unwrap_or(false) {
                if let Ok(mut conn) = FramedConn::connect(&sock) {
                    conn.conn().register(reactor.registry(), Token(1)).unwrap();
                    break conn;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let mut h = Self {
            process,
            dir,
            reactor,
            conn,
            received: 0,
            end: 0,
            tail: Vec::new(),
            gaps: Vec::new(),
            exit: None,
            data_after_exit: 0,
            runs: vec![Vec::new()],
            auto_ack: false,
            hello: false,
        };
        assert!(h.until(Duration::from_secs(5), |h| h.hello), "no greeting");
        h
    }

    fn send(&mut self, message: &Control) {
        self.conn.send_control(message).unwrap();
        self.conn.flush().unwrap();
    }

    fn attach(&mut self, flow: Option<bool>) {
        let pid = std::process::id();
        if let Some(flow) = flow {
            self.send(&Control::Attach { from_offset: 0, pid, flow });
            return;
        }
        // A server from before flow control: no `flow` at all.
        let Value::Object(older) = json!({ "t": "ATTACH", "fromOffset": 0, "pid": pid }) else { unreachable!() };
        self.send(&Control::Unknown(older));
    }

    fn ack(&mut self, offset: u64) {
        self.send(&Control::Ack { offset });
    }

    /// Reads for up to `wait`.
    fn poll(&mut self, wait: Duration) {
        let due = self.reactor.now().time.after(u64::try_from(wait.as_millis()).unwrap());
        self.reactor.wait(Some(due)).unwrap();
        for r in self.reactor.ready().to_vec() {
            self.conn.conn().on_ready(&r);
        }
        // in the order they came: output read in one go with the exit came before it or after it
        let mut frames: Vec<Got> = Vec::new();
        let end = self.conn.conn().read(|f| match f {
            Frame::Data(p) => {
                let d = decode_data(p).unwrap();
                frames.push(Got::Data(d.offset, d.bytes.to_vec()));
            }
            Frame::Control(c) => frames.push(Got::Control(Box::new(c))),
            _ => {}
        });
        for frame in frames {
            let c = match frame {
                Got::Data(offset, bytes) => {
                    self.on_data(offset, &bytes);
                    continue;
                }
                Got::Control(c) => *c,
            };
            match c {
                Control::HHello(_) => self.hello = true,
                Control::Gap { from, to } => self.gaps.push((from, to)),
                Control::Exit(e) => self.exit = Some(e),
                Control::Ping { seq } => self.send(&Control::Pong { seq }),
                _ => {}
            }
        }
        if self.auto_ack && self.end > 0 {
            self.ack(self.end);
        }
        self.conn.flush().unwrap();
        assert!(matches!(end, ReadEnd::Open | ReadEnd::Closed), "{end:?}");
    }

    fn on_data(&mut self, offset: u64, bytes: &[u8]) {
        self.received += bytes.len();
        if offset != self.end {
            self.runs.push(Vec::new());
        }
        if let Some(run) = self.runs.last_mut() {
            run.extend_from_slice(bytes);
        }
        self.end = offset + bytes.len() as u64;
        self.tail.extend_from_slice(bytes);
        let cut = self.tail.len().saturating_sub(32);
        self.tail.drain(..cut);
        if self.exit.is_some() {
            self.data_after_exit += bytes.len();
        }
    }

    fn until(&mut self, within: Duration, done: impl Fn(&Self) -> bool) -> bool {
        let deadline = Instant::now() + within;
        while !done(self) {
            if Instant::now() >= deadline {
                return false;
            }
            self.poll(Duration::from_millis(20));
        }
        true
    }

    fn wait(&mut self, ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < deadline {
            self.poll(Duration::from_millis(10));
        }
    }

    fn tail_has(&self, s: &[u8]) -> bool {
        self.tail.windows(s.len()).any(|w| w == s)
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.conn.send_control(&Control::Signal { sig: "SIGTERM".into() });
        let _ = self.conn.send_control(&Control::Release);
        let _ = self.conn.flush();
        if let Ok(pid) = i32::try_from(self.process.id()) {
            let _ = kill(pid, Signal::Term);
        }
        let _ = self.process.wait();
        if std::thread::panicking() {
            // what the holder said of it, for a failure on a machine only CI has
            let log = Layout::new(&self.dir).log_file("flow1", "holder").ok().and_then(|f| fs::read_to_string(f).ok());
            eprintln!("---- the holder's log\n{}", log.unwrap_or_else(|| "(none)".to_owned()));
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_server_that_keeps_up_loses_nothing_through_a_ring_far_smaller_than_the_output() {
    let mut h = Holder::start("keeps-up", &format!("{PRINTS}; sleep 60"), &json!({}));
    h.auto_ack = true;
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(20), |h| h.tail_has(b"END")), "the end of the output");
    assert_eq!(h.gaps, []);
    assert!(h.received > 8_000_000, "{} bytes arrived", h.received);
}

#[test]
fn a_server_that_does_not_acknowledge_stops_the_child_at_the_limit_and_only_until_it_does() {
    let mut h = Holder::start("no-ack", &format!("{PRINTS}; sleep 60"), &json!({ "drainAfterMs": 600_000 }));
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(5), |h| h.received >= HIGH), "output up to the limit");
    h.wait(300);
    let stopped = h.received;
    assert!(stopped < RING, "{stopped} bytes sent, more than the ring can keep");
    h.wait(300);
    assert_eq!(h.received, stopped, "the child is blocked");
    h.ack(h.end);
    assert!(h.until(Duration::from_secs(5), |h| h.received > stopped), "output to resume");
    assert_eq!(h.gaps, []);
}

#[test]
fn a_server_that_goes_quiet_can_never_hang_the_child() {
    let mut h = Holder::start("quiet", &format!("{PRINTS}; sleep 60"), &json!({ "drainAfterMs": 300 }));
    h.attach(Some(true));
    assert!(
        h.until(Duration::from_secs(20), |h| h.tail_has(b"END")),
        "the child to run to the end with nobody acknowledging"
    );
    assert!(h.received > 8_000_000);
}

#[test]
fn an_older_server_that_never_asked_for_flow_control_gets_none() {
    let mut h = Holder::start("older", &format!("{PRINTS}; sleep 60"), &json!({ "drainAfterMs": 600_000 }));
    h.attach(None);
    assert!(h.until(Duration::from_secs(20), |h| h.tail_has(b"END")), "the child to run to the end");
}

#[test]
fn a_child_that_dies_while_the_holder_is_paused_has_what_it_printed_read_and_the_exit_comes_after_it() {
    let mut h = Holder::start(
        "dies-paused",
        "printf start; exec head -c 8000000 /dev/zero",
        &json!({ "drainAfterMs": 600_000 }),
    );
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(5), |h| h.received >= HIGH), "output up to the limit");
    h.wait(100);
    h.send(&Control::Signal { sig: "SIGTERM".into() });
    assert!(h.until(Duration::from_secs(5), |h| h.exit.is_some()), "the exit");
    h.wait(100);
    assert_eq!(h.data_after_exit, 0, "nothing arrives after the exit");
    assert_eq!(h.exit.as_ref().and_then(|e| e.signal.as_deref()), Some("SIGTERM"));
}

#[test]
fn the_exit_of_a_child_that_printed_a_lot_and_left_does_not_overtake_its_output() {
    let mut h = Holder::start("exit-7", &format!("{PRINTS}; exit 7"), &json!({}));
    h.auto_ack = true;
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(20), |h| h.exit.is_some()), "the exit");
    assert_eq!(h.exit.as_ref().and_then(|e| e.code), Some(7));
    assert!(h.tail_has(b"END"), "the last line arrived before the exit did");
}

#[test]
fn something_the_child_left_behind_writing_while_the_holder_is_paused_nothing_arrives_twice() {
    // a child in a session of its own: setsid(1), or the system's perl where there is none (macOS); whole numbers, which BSD
    // seq writes as 1e+06 from a million on without -f. The shell leaves once the child is in its own session, which it
    // marks: the hangup of the shell leaving would end a child still starting up.
    let marked = Holder::dir("left-behind").join("detached");
    let script = format!(
        "M='{}'; if command -v setsid >/dev/null; then setsid sh -c ': > \"$0\"; exec seq -f %.0f 1 2000000' \"$M\" & \
         else /usr/bin/perl -MPOSIX -e 'POSIX::setsid(); open my $f, \">\", shift; close $f; exec @ARGV' \"$M\" seq -f %.0f 1 2000000 & fi; \
         while [ ! -e \"$M\" ]; do sleep 0.01; done; exit 0",
        marked.display()
    );
    let mut h = Holder::start("left-behind", &script, &json!({ "drainAfterMs": 600_000 }));
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(15), |h| h.exit.is_some()), "the child to be seen gone");
    let mut numbers: Vec<u64> = Vec::new();
    for run in &h.runs {
        let text = String::from_utf8_lossy(run);
        let lines: Vec<&str> = text.split("\r\n").collect();
        if lines.len() > 2 {
            numbers.extend(lines[1..lines.len() - 1].iter().filter_map(|l| l.parse::<u64>().ok()));
        }
    }
    assert!(numbers.len() > 100, "{} lines", numbers.len());
    for pair in numbers.windows(2) {
        assert!(pair[1] > pair[0], "{} then {}", pair[0], pair[1]);
    }
}

#[test]
fn what_a_paused_pty_had_already_given_comes_out_once_however_it_is_read() {
    let script = "printf '%01500d' 0; exec sleep 30";
    let mut h = Holder::start("paused-once", script, &json!({ "flowHighBytes": 1000, "drainAfterMs": 600_000 }));
    h.attach(Some(true));
    assert!(h.until(Duration::from_secs(5), |h| h.received >= 1000), "output up to the limit");
    h.send(&Control::Signal { sig: "SIGTERM".into() });
    assert!(h.until(Duration::from_secs(5), |h| h.exit.is_some()), "the exit");
    assert_eq!(h.received, 1500, "every byte, once");
    assert_eq!(h.gaps, []);
}
