//! The server's core driven as the run loop drives it, with a holder and clients that are only frames: what
//! `test/unit/resume.test.js` and `test/unit/remote.test.js` check of the Node session, and the flows they go through.

use std::path::{Path, PathBuf};

use nmux_io::{Now, OutBuf, Time};
use nmux_server::config::Config;
use nmux_server::core::{ConnId, Effect, Event, Options, Probe, Server};
use nmux_server::spec::Spec;
use nmux_wire::{
    CTL_PROTO, ChildInfo, Control, Flags, Frame, FrameDecoder, FrameType, HHello, HOLDER_PROTO, Hello, Resized, Ring,
    Size, encode_data, encode_frame,
};
use serde_json::{Value, json};

#[derive(Debug)]
struct Quiet;

impl Probe for Quiet {
    fn alive(&self, _pid: u32, _start: Option<&str>) -> bool {
        false
    }
    fn proc_start(&self, _pid: u32) -> Option<String> {
        None
    }
    fn locked(&self, _path: &Path) -> bool {
        false
    }
    fn environ(&self, _pid: u32, _key: &str) -> Option<String> {
        None
    }
    fn host(&self) -> (Option<String>, String, Option<String>) {
        (None, "test".into(), None)
    }
}

/// What came out of a connection, owned.
#[derive(Clone, Debug, PartialEq)]
enum Out {
    Control(Box<Control>),
    Output(Vec<u8>),
}

fn drain(out: &mut OutBuf) -> Vec<Out> {
    let mut got = Vec::new();
    let mut d = FrameDecoder::new();
    let bytes = out.pending().to_vec();
    let mut at = 0;
    while let Ok(Some((f, n))) = d.decode(&bytes[at..]) {
        match f {
            Frame::Control(c) => got.push(Out::Control(Box::new(c))),
            Frame::Output(b) => got.push(Out::Output(b.to_vec())),
            _ => {}
        }
        at += n;
    }
    out.consume(out.len());
    got
}

fn text(outs: &[Out]) -> String {
    outs.iter()
        .filter_map(|o| if let Out::Output(b) = o { Some(String::from_utf8_lossy(b).into_owned()) } else { None })
        .collect()
}

fn controls(outs: &[Out]) -> Vec<&Control> {
    outs.iter().filter_map(|o| if let Out::Control(c) = o { Some(&**c) } else { None }).collect()
}

struct H {
    server: Server,
    now: Now,
    next_conn: u64,
    _dir: Dir,
}

/// A directory removed when the test ends.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    let d = std::env::temp_dir().join(format!("nmux-core-{}-{}", std::process::id(), rand_suffix()));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

impl H {
    fn new(patch: &Value, recover: bool) -> Self {
        let d = dir();
        let mut spec = json!({
            "id": "t1", "name": "demo", "runtimeDir": d.0, "child": { "argv": ["sh"], "env": {}, "cwd": d.0 },
            "pty": { "cols": 80, "rows": 24 },
        });
        if let (Some(o), Some(p)) = (spec.as_object_mut(), patch.as_object()) {
            o.extend(p.clone());
        }
        let spec = Spec::parse(spec.to_string().as_bytes()).unwrap();
        let config = spec.config.as_ref().map_or_else(Config::default, Config::from_value);
        let now = Now { time: Time::from_ms(1000), wall_ms: 1_793_610_000_000 };
        let server = Server::new(Options {
            spec,
            recover,
            wait_for_client: false,
            initial_state: None,
            pid: 4242,
            server_argv: vec!["nmux".into(), "__server".into()],
            probe: Box::new(Quiet),
            spool: None,
            config,
            now,
        });
        Self { server, now, next_conn: 10, _dir: d }
    }

    fn event(&mut self, e: Event<'_>) {
        self.server.on_event(e, self.now);
    }

    fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.server.effects)
    }

    /// The session starts, and its holder answers with `hello`.
    fn start(&mut self, hello: &HHello) {
        self.event(Event::Started);
        assert!(self.effects().contains(&Effect::ConnectHolder));
        self.event(Event::HolderConnected);
        let mut buf = Vec::new();
        encode_frame(
            &mut buf,
            FrameType::Control,
            serde_json::to_vec(&Control::HHello(hello.clone())).unwrap().as_slice(),
        )
        .unwrap();
        self.holder_bytes(&buf);
    }

    fn holder_bytes(&mut self, buf: &[u8]) {
        let mut d = FrameDecoder::new();
        let mut at = 0;
        while let Ok(Some((f, n))) = d.decode(&buf[at..]) {
            self.server.on_event(Event::HolderFrame(f), self.now);
            at += n;
        }
    }

    fn holder_control(&mut self, c: &Control) {
        let mut buf = Vec::new();
        encode_frame(&mut buf, FrameType::Control, serde_json::to_vec(c).unwrap().as_slice()).unwrap();
        self.holder_bytes(&buf);
    }

    fn data(&mut self, offset: u64, bytes: &str) {
        let mut buf = Vec::new();
        encode_data(&mut buf, offset, bytes.as_bytes()).unwrap();
        self.holder_bytes(&buf);
    }

    fn holder_sent(&mut self) -> Vec<Out> {
        self.server.holder_out().map(drain).unwrap_or_default()
    }

    fn conn(&mut self) -> ConnId {
        self.next_conn += 1;
        let conn = ConnId(self.next_conn);
        self.event(Event::Accepted(conn));
        conn
    }

    fn say(&mut self, conn: ConnId, c: &Control) {
        let mut buf = Vec::new();
        encode_frame(&mut buf, FrameType::Control, serde_json::to_vec(c).unwrap().as_slice()).unwrap();
        let mut d = FrameDecoder::new();
        if let Ok(Some((f, _))) = d.decode(&buf) {
            self.server.on_event(Event::Frame(conn, f), self.now);
        }
    }

    fn sent(&mut self, conn: ConnId) -> Vec<Out> {
        self.server.out(conn).map(drain).unwrap_or_default()
    }

    /// A terminal of this size attaches.
    fn attach(&mut self, cols: u32, rows: u32, resume: Option<Value>, terminal: Option<&str>) -> ConnId {
        let conn = self.conn();
        let hello = Hello {
            proto: CTL_PROTO,
            role: "attach".into(),
            cols,
            rows,
            cursor_row: 1,
            pid: 1,
            label: "t".into(),
            terminal: Some(terminal.map(str::to_owned)),
            resume,
            flags: Flags::default(),
            ..Hello::default()
        };
        self.say(conn, &Control::Hello(hello));
        self.tick(0); // a join goes on after what came with the HELLO
        conn
    }

    fn control(&mut self) -> ConnId {
        let conn = self.conn();
        self.say(conn, &Control::Hello(Hello::control(1, "test")));
        self.sent(conn);
        conn
    }

    fn req(&mut self, conn: ConnId, op: &str, args: Value) -> Vec<Out> {
        self.say(conn, &Control::Req { id: json!(1), op: op.into(), args });
        self.sent(conn)
    }

    fn tick(&mut self, ms: u64) {
        let end = self.now.time.after(ms);
        while let Some(due) = self.server.next_due().filter(|d| *d <= end) {
            let step = due.since(self.now.time);
            self.now = self.now.after(step);
            self.event(Event::Tick);
        }
        let rest = end.since(self.now.time);
        self.now = self.now.after(rest);
        self.event(Event::Tick);
    }
}

fn hello(generation: u64, ring: (u64, u64)) -> HHello {
    HHello {
        proto: HOLDER_PROTO,
        holder_version: "test".into(),
        generation,
        pid: 7,
        pty: Size { cols: 80, rows: 24 },
        ring: Ring { start: ring.0, end: ring.1 },
        resize_log: vec![Resized { offset: 0, cols: 80, rows: 24 }],
        child: ChildInfo { pid: 8, proc_start: None },
        caps: Some(vec!["flow".into()]),
        ..HHello::default()
    }
}

fn res(outs: &[Out]) -> Option<nmux_wire::Res> {
    controls(outs).into_iter().find_map(|c| if let Control::Res(r) = c { Some(r.clone()) } else { None })
}

#[test]
fn a_new_session_attaches_from_the_start_and_acknowledges_what_it_parsed() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    let sent = h.holder_sent();
    assert!(controls(&sent).iter().any(|c| matches!(c, Control::Attach { from_offset: 0, flow: true, .. })));
    h.data(0, "hello\r\n");
    assert!(controls(&h.holder_sent()).iter().any(|c| matches!(c, Control::Ack { offset: 7 })));
}

#[test]
fn a_terminal_coming_back_gets_what_came_after_the_point_it_reached() {
    let mut h = H::new(&json!({}), true);
    h.start(&hello(2, (0, 16)));
    h.data(0, "0123456789");
    h.data(10, "abc");
    h.data(13, "def");
    let c = h.attach(80, 24, Some(json!({ "gen": 2, "offset": 10, "cols": 80, "rows": 24 })), None);
    let got = h.sent(c);
    let cs = controls(&got);
    assert!(cs.iter().any(|c| matches!(c, Control::SnapshotBegin { lines: 0, .. })));
    assert!(cs.iter().any(|c| matches!(c, Control::SnapshotEnd)));
    assert_eq!(text(&got), "abcdef", "only what came after, and no join");
}

#[test]
fn a_terminal_that_cannot_be_vouched_for_gets_a_join() {
    for resume in [
        json!({ "gen": 1, "offset": 10, "cols": 80, "rows": 24 }),
        json!({ "gen": 2, "offset": 10, "cols": 70, "rows": 24 }),
    ] {
        let mut h = H::new(&json!({}), true);
        h.start(&hello(2, (0, 13)));
        h.data(0, "0123456789");
        h.data(10, "abc");
        let c = h.attach(80, 24, Some(resume.clone()), None);
        let got = text(&h.sent(c));
        assert!(got.contains("0123456789abc"), "{resume}: {got:?}");
    }
}

#[test]
fn a_new_server_says_nothing_about_the_shell_until_it_has_read_back_all_there_is() {
    let mut h = H::new(&json!({ "shell": { "token": "tok" } }), true);
    h.start(&hello(1, (0, 20)));
    let k = h.control();
    let answered = h.req(k, "COMMANDS", json!({}));
    assert_eq!(res(&answered), None, "half a history would say the shell is not at a prompt");
    h.data(0, "01234567890123456789");
    let got = h.sent(k);
    assert!(res(&got).is_some_and(|r| r.ok), "{got:?}");
}

#[test]
fn capture_with_no_history_is_what_the_emulator_has() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "what the emulator has\r\n");
    let k = h.control();
    let got = h.req(k, "CAPTURE", json!({}));
    assert_eq!(text(&got), "what the emulator has\n");
    assert!(res(&got).is_some_and(|r| r.ok));
}

fn managed() -> Value {
    json!({ "managed": { "stays": true, "stopGraceMs": 5000 } })
}

/// A controller, subscribed and claiming the session.
fn controller(h: &mut H) -> ConnId {
    let k = h.control();
    let got = h.req(k, "SUBSCRIBE", json!({ "controller": true }));
    assert!(res(&got).is_some_and(|r| r.ok));
    k
}

fn events(outs: &[Out]) -> Vec<String> {
    controls(outs)
        .into_iter()
        .filter_map(|c| if let Control::Event(e) = c { Some(e.event.clone()) } else { None })
        .collect()
}

#[test]
fn a_stop_gives_the_controller_first_go_and_its_go_ahead_is_heard() {
    let mut h = H::new(&managed(), false);
    h.start(&hello(1, (0, 0)));
    let k = controller(&mut h);
    let s = h.control();
    h.req(s, "STOP", json!({}));
    assert!(events(&h.sent(k)).contains(&"stopping".to_owned()));
    h.holder_sent();
    h.req(k, "STOP_PROCEED", json!({}));
    assert!(
        controls(&h.holder_sent()).iter().any(|c| matches!(c, Control::CloseMaster)),
        "the hang-up follows the go-ahead"
    );
}

#[test]
fn a_controller_that_never_answers_is_waited_for_only_so_long() {
    let mut h = H::new(&managed(), false);
    h.start(&hello(1, (0, 0)));
    let _k = controller(&mut h);
    let s = h.control();
    h.req(s, "STOP", json!({}));
    h.holder_sent();
    h.tick(4999);
    assert!(!controls(&h.holder_sent()).iter().any(|c| matches!(c, Control::CloseMaster)));
    h.tick(1);
    assert!(controls(&h.holder_sent()).iter().any(|c| matches!(c, Control::CloseMaster)));
}

#[test]
fn the_record_is_waited_for_once_the_session_has_stopped_and_not_after_it_came() {
    for recorded_first in [true, false] {
        let mut h = H::new(&managed(), false);
        h.start(&hello(1, (0, 0)));
        let k = controller(&mut h);
        if recorded_first {
            h.req(k, "RECORDED", json!({}));
        }
        let s = h.control();
        h.req(s, "STOP", json!({}));
        h.req(k, "STOP_PROCEED", json!({}));
        h.holder_control(&Control::Exit(nmux_wire::Exit {
            code: Some(0),
            at: "x".into(),
            ..nmux_wire::Exit::default()
        }));
        h.effects();
        h.tick(1200); // the joins under way and the last word, well within the 2 s a record is waited for
        let exited = h.effects().iter().any(|e| matches!(e, Effect::Exit { leaving: false }));
        assert_eq!(exited, recorded_first, "recorded first: {recorded_first}");
        if !recorded_first {
            h.req(k, "RECORDED", json!({}));
            h.tick(200);
            assert!(h.effects().iter().any(|e| matches!(e, Effect::Exit { leaving: false })));
        }
    }
}

#[test]
fn input_sent_with_the_hello_comes_before_the_join_is_over_and_is_not_taken() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "$ ");
    h.holder_sent();
    let c = h.conn();
    let hello = Hello { proto: CTL_PROTO, role: "attach".into(), cols: 80, rows: 24, pid: 1, ..Hello::default() };
    h.say(c, &Control::Hello(hello));
    let mut buf = Vec::new();
    encode_frame(&mut buf, FrameType::Input, b"early\r").unwrap();
    let mut d = FrameDecoder::new();
    if let Ok(Some((f, _))) = d.decode(&buf) {
        h.server.on_event(Event::Frame(c, f), h.now);
    }
    h.tick(10);
    assert!(controls(&h.sent(c)).iter().any(|m| matches!(m, Control::SnapshotEnd)));
    assert_eq!(h.server.holder_out().map(|o| o.len()), Some(0), "nothing was written to the program");
}
