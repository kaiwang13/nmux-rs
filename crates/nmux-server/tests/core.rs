//! The server's core driven as the run loop drives it, with a holder and clients that are only frames: what
//! `test/unit/resume.test.js` and `test/unit/remote.test.js` check of the Node session, and the flows they go through.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use nmux_io::{Now, OutBuf, Time};
use nmux_server::config::Config;
use nmux_server::core::{ConnId, Effect, Event, Options, Probe, Server};
use nmux_server::spec::Spec;
use nmux_wire::{
    CTL_PROTO, ChildInfo, Control, Flags, Frame, FrameDecoder, FrameType, HHello, HOLDER_PROTO, Hello, Resized, Ring,
    Size, decode_write, encode_data, encode_frame,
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
    Write(Vec<u8>),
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
            Frame::Write(p) => got.push(Out::Write(decode_write(p).unwrap().bytes.to_vec())),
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

fn count(s: &str, part: &str) -> usize {
    s.matches(part).count()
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
        Self::after(patch, recover, None)
    }

    /// The same where a server before this one left `record`.
    fn after(patch: &Value, recover: bool, record: Option<Value>) -> Self {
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
            initial_state: record,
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
        self.attach_as(cols, rows, resume, terminal, None, false)
    }

    /// A terminal attaches with its ssh agent, or only to watch.
    fn attach_as(
        &mut self,
        cols: u32,
        rows: u32,
        resume: Option<Value>,
        terminal: Option<&str>,
        agent: Option<&str>,
        view: bool,
    ) -> ConnId {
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
            agent: Some(agent.map(str::to_owned)),
            resume,
            flags: Flags { view: view.then_some(true), ..Flags::default() },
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

// ---- the terminal's colour scheme -------------------------------------------------------------------------------------

fn type_in(h: &mut H, conn: ConnId, bytes: &str) {
    let mut buf = Vec::new();
    encode_frame(&mut buf, FrameType::Input, bytes.as_bytes()).unwrap();
    let mut d = FrameDecoder::new();
    if let Ok(Some((f, _))) = d.decode(&buf) {
        h.server.on_event(Event::Frame(conn, f), h.now);
    }
}

/// What the holder was given to write to the program.
fn written(h: &mut H) -> String {
    h.holder_sent()
        .iter()
        .filter_map(|o| if let Out::Write(b) = o { Some(String::from_utf8_lossy(b).into_owned()) } else { None })
        .collect()
}

#[test]
fn a_program_with_mode_2031_hears_a_new_colour_scheme_once_and_each_terminal_that_attaches_is_asked() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "\x1b[?2031h");
    let a = h.attach(80, 24, None, None);
    let join = text(&h.sent(a));
    let (on, ask) = (join.find("\x1b[?2031h"), join.find("\x1b[?996n"));
    assert!(on.is_some() && ask > on, "the join turns the reports on, then asks: {join:?}");
    written(&mut h);

    type_in(&mut h, a, "\x1b[?997;1n");
    assert_eq!(written(&mut h), "\x1b[?997;1n", "news to the program");
    let b = h.attach(80, 24, None, None);
    assert!(text(&h.sent(b)).contains("\x1b[?996n"));
    type_in(&mut h, b, "\x1b[?997;1n");
    type_in(&mut h, a, "\x1b[?997;1n");
    assert_eq!(written(&mut h), "", "the same scheme again is not news, from whichever terminal");
    type_in(&mut h, b, "\x1b[?997;2n");
    type_in(&mut h, a, "\x1b[?997;2n");
    assert_eq!(written(&mut h), "\x1b[?997;2n", "a change is heard once, though both terminals report it");

    h.data(10, "\x1b[?2031l\x1b[?2031h"); // the program turns them off and on: what it hears next is news
    type_in(&mut h, a, "\x1b[?997;2n");
    assert_eq!(written(&mut h), "\x1b[?997;2n");
}

#[test]
fn a_program_that_asks_for_the_colour_scheme_is_answered_by_a_terminal_once_per_question() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "$ ");
    let a = h.attach(80, 24, None, None);
    assert!(!text(&h.sent(a)).contains("\x1b[?996n"), "a program that never asked is not asked for");
    type_in(&mut h, a, "\x1b[?997;1n");
    assert_eq!(written(&mut h), "", "nor told");

    h.data(2, "\x1b[?996n");
    assert!(text(&h.sent(a)).contains("\x1b[?996n"), "its question goes on to the terminal, which alone knows");
    type_in(&mut h, a, "\x1b[?997;2n");
    assert_eq!(written(&mut h), "\x1b[?997;2n", "the answer");
    type_in(&mut h, a, "\x1b[?997;2n");
    assert_eq!(written(&mut h), "", "and only one");
}

/// A terminal attaches still holding these kitty keyboard flags from a server, maybe coming back to where it was.
fn attach_holding(h: &mut H, keyboard: u8, resume: Option<Value>) -> ConnId {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 80,
        rows: 24,
        pid: 1,
        resume,
        keyboard: Some(keyboard).filter(|&k| k != 0),
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    conn
}

#[test]
fn a_join_says_the_programs_keyboard_flags_and_first_takes_off_what_a_terminal_still_had() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "\x1b[>1u\x1b[>5u$ ");
    let a = h.attach(80, 24, None, None);
    let join = text(&h.sent(a));
    assert_eq!(count(&join, "\x1b[>"), 1, "one entry of nmux's own, not the program's two: {join:?}");
    assert!(join.contains("\x1b[>5u"));
    h.data(12, "\x1b[<u");
    assert_eq!(text(&h.sent(a)), "\x1b[=1;1u");

    let b = attach_holding(&mut h, 3, None);
    let join = text(&h.sent(b));
    assert!(join.starts_with("\x1b[<u"), "{join:?}");
    assert_eq!(count(&join, "\x1b[>1u"), 1);
}

#[test]
fn a_terminal_coming_back_is_told_what_changed_from_the_flags_it_says_it_still_has() {
    for (holding, told) in [(1, "\x1b[<u"), (0, "")] {
        let mut h = H::new(&json!({}), true);
        h.start(&hello(2, (0, 14)));
        h.data(0, "\x1b[>1u01234");
        h.data(10, "\x1b[<u");
        let c = attach_holding(&mut h, holding, Some(json!({ "gen": 2, "offset": 10, "cols": 80, "rows": 24 })));
        assert_eq!(text(&h.sent(c)), told, "holding {holding}");
    }
}

#[test]
fn a_redraw_asked_for_takes_off_what_the_terminal_says_it_still_holds() {
    for (holding, takes_off) in [(None, false), (Some(1), true)] {
        let mut h = H::new(&json!({}), false);
        h.start(&hello(1, (0, 0)));
        h.data(0, "\x1b[?1049h\x1b[>1u");
        let c = h.attach(80, 24, None, None);
        h.sent(c);
        h.say(c, &Control::Resync { alt: Some(false), skipped: Some(0), keyboard: holding });
        let got = read_until(&mut h, c, |_, got| text(got).contains("\x1b[?1049h"));
        let redraw = text(&got);
        assert_eq!(redraw.starts_with("\x1b[<u"), takes_off, "holding {holding:?}: {redraw:?}");
        assert_eq!(count(&redraw, "\x1b[>1u"), 1, "and says them again on the alternate screen");
    }
}

#[test]
fn a_terminal_that_attaches_later_shows_the_colours_and_progress_the_program_set() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    let out = "\x1b]11;#101010\x07\x1b]4;1;red;2;?\x07\x1b]4;3;blue\x1b\\\x1b]9;4;1;30\x07$ ";
    h.data(0, out);
    let a = h.attach(80, 24, None, None);
    let join = text(&h.sent(a));
    assert!(join.contains("\x1b]4;3;blue\x07\x1b]11;#101010\x07\x1b]9;4;1;30\x07"), "{join:?}");
    assert!(!join.contains("red"), "with a question in it, it went to no terminal");

    let more = "\x1b]9;4;0\x07\x1b]104;3\x07\x1b]12;green\x07";
    h.data(out.len() as u64, more);
    assert_eq!(text(&h.sent(a)), more, "and on to a terminal attached, as it came");
    let b = h.attach(80, 24, None, None);
    let join = text(&h.sent(b));
    assert!(
        join.contains("\x1b]11;#101010\x07\x1b]12;green\x07\x1b[")
            && !join.contains("\x1b]9;4")
            && !join.contains("\x1b]4;"),
        "{join:?}"
    );

    h.data((out.len() + more.len()) as u64, "\x1bc\x1b]9;4;3\x07");
    let c = h.attach(80, 24, None, None);
    let join = text(&h.sent(c));
    assert!(join.contains("\x1b]9;4;3\x07") && !join.contains("\x1b]1"), "RIS took the colours: {join:?}");
}

/// A terminal attaches saying which of the program's clipboard writes it takes.
fn attach_taking(h: &mut H, clipboard: Option<&str>, resume: Option<Value>) -> ConnId {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 80,
        rows: 24,
        cursor_row: 1,
        pid: 1,
        terminal: Some(None),
        resume,
        clipboard: clipboard.map(str::to_owned),
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    h.sent(conn);
    conn
}

#[test]
fn a_clipboard_write_goes_to_the_terminal_that_typed_last_if_it_takes_them_and_to_one_that_takes_all() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    let typist = attach_taking(&mut h, Some("last-typist"), None);
    let other = attach_taking(&mut h, Some("last-typist"), None);
    let all = attach_taking(&mut h, Some("all"), None);
    let none = attach_taking(&mut h, None, None);
    let mut at = 0;
    let mut write = |h: &mut H, n: u32| {
        let out = format!("{n}\x1b]52;c;{}\x07\x1b]52;c;?\x07", ["QQ==", "Qg==", "Qw==", "RA=="][n as usize]);
        h.data(at, &out);
        at += out.len() as u64;
        [typist, other, all, none].map(|c| text(&h.sent(c)))
    };
    let given = |n: u32| format!("{n}\x1b]52;c;{}\x07", ["QQ==", "Qg==", "Qw==", "RA=="][n as usize]);
    let not = |n: u32| n.to_string();
    assert_eq!(write(&mut h, 0), [not(0), not(0), given(0), not(0)], "nobody has typed");
    type_in(&mut h, typist, "x");
    assert_eq!(write(&mut h, 1), [given(1), not(1), given(1), not(1)]);
    type_in(&mut h, other, "y");
    assert_eq!(write(&mut h, 2), [not(2), given(2), given(2), not(2)]);
    type_in(&mut h, none, "z");
    assert_eq!(write(&mut h, 3), [not(3), not(3), given(3), not(3)], "the one that typed last takes none");
    let later = attach_taking(&mut h, Some("all"), None);
    type_in(&mut h, later, "w");
    let join = text(&h.sent(later));
    assert!(!join.contains("]52"), "a join sets no clipboard: {join:?}");
}

#[test]
fn what_a_terminal_missed_while_away_is_sent_without_the_clipboard_writes_in_it() {
    let mut h = H::new(&json!({}), true);
    let missed = "a\x1b]52;c;QQ==\x07b";
    h.start(&hello(2, (0, 10 + missed.len() as u64)));
    h.data(0, "0123456789");
    h.data(10, missed);
    let back = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 80,
        rows: 24,
        pid: 1,
        resume: Some(json!({ "gen": 2, "offset": 10, "cols": 80, "rows": 24 })),
        clipboard: Some("all".into()),
        ..Hello::default()
    };
    h.say(back, &Control::Hello(hello));
    h.tick(0);
    assert_eq!(text(&h.sent(back)), "ab", "only what came after, and no clipboard write");
    h.data(10 + missed.len() as u64, "\x1b]52;c;Qg==\x07");
    assert_eq!(text(&h.sent(back)), "\x1b]52;c;Qg==\x07", "and one written now");
}

/// A holder that takes the colours of the terminals that attach.
fn colors_hello() -> HHello {
    HHello { caps: Some(vec!["flow".into(), "colors".into()]), ..hello(1, (0, 0)) }
}

fn colours(fg: &str, bg: &str) -> nmux_wire::Colors {
    nmux_wire::Colors { fg: Some(fg.into()), bg: Some(bg.into()) }
}

/// A terminal attaches and says its colours, or only watches.
fn attach_with(h: &mut H, colors: Option<nmux_wire::Colors>, view: bool) -> ConnId {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 80,
        rows: 24,
        pid: 1,
        colors,
        flags: Flags { view: view.then_some(true), ..Flags::default() },
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    conn
}

#[test]
fn the_holder_answers_with_the_colours_of_the_terminal_that_attached_last_and_hears_each_change_once() {
    let mut h = H::new(&json!({ "termColors": { "fg": "rgb:0/0/0", "bg": "rgb:ffff/ffff/ffff" } }), false);
    h.start(&colors_hello());
    h.holder_sent();
    let dark = colours("rgb:c5c5/c8c8/c6c6", "rgb:1e1e/2222/2727");
    attach_with(&mut h, Some(dark.clone()), false);
    let sent = h.holder_sent();
    assert_eq!(controls(&sent), [&Control::Colors(dark.clone())]);

    attach_with(&mut h, Some(dark.clone()), false);
    attach_with(&mut h, Some(colours("rgb:1/1/1", "rgb:2/2/2")), true);
    attach_with(&mut h, None, false);
    let bad = nmux_wire::Colors { fg: Some("rgb:1/1/1\x1b]2;owned\x07".into()), bg: None };
    attach_with(&mut h, Some(bad), false);
    let sent = h.holder_sent();
    assert!(
        !controls(&sent).iter().any(|c| matches!(c, Control::Colors(_))),
        "{sent:?}: the same, a viewer's, none, or not a colour"
    );

    attach_with(&mut h, Some(nmux_wire::Colors { fg: None, bg: Some("rgb:ffff/ffff/ffff".into()) }), false);
    let sent = h.holder_sent();
    let light = nmux_wire::Colors { fg: dark.fg.clone(), bg: Some("rgb:ffff/ffff/ffff".into()) };
    assert_eq!(controls(&sent), [&Control::Colors(light)], "what a terminal did not say is kept");
}

#[test]
fn a_holder_from_an_older_release_is_not_told_colours_and_one_that_connects_later_is() {
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    h.holder_sent();
    attach_with(&mut h, Some(colours("rgb:1/1/1", "rgb:2/2/2")), false);
    assert!(!controls(&h.holder_sent()).iter().any(|c| matches!(c, Control::Colors(_))));

    let mut h = H::new(&json!({}), false);
    h.event(Event::Started);
    attach_with(&mut h, Some(colours("rgb:1/1/1", "rgb:2/2/2")), false);
    h.event(Event::HolderConnected);
    let mut buf = Vec::new();
    encode_frame(
        &mut buf,
        FrameType::Control,
        serde_json::to_vec(&Control::HHello(colors_hello())).unwrap().as_slice(),
    )
    .unwrap();
    h.holder_bytes(&buf);
    let sent = h.holder_sent();
    assert!(
        controls(&sent).contains(&&Control::Colors(colours("rgb:1/1/1", "rgb:2/2/2"))),
        "told once it is there: {sent:?}"
    );
}

#[test]
fn a_terminal_whose_colour_scheme_changes_is_asked_its_colours_and_the_holder_answers_with_them() {
    let mut h = H::new(&json!({}), false);
    h.start(&colors_hello());
    h.data(0, "$ ");
    let dark = colours("rgb:c5c5/c8c8/c6c6", "rgb:1e1e/2222/2727");
    let a = attach_with(&mut h, Some(dark), false);
    let v = attach_with(&mut h, None, true);
    h.sent(a);
    h.sent(v);
    h.holder_sent();
    type_in(&mut h, a, "\x1b[?997;1n");
    type_in(&mut h, v, "\x1b[?997;1n");
    type_in(&mut h, v, "\x1b[?997;2n");
    assert!(!text(&h.sent(a)).contains("\x1b]11;?"), "a first report changes nothing");
    assert!(!text(&h.sent(v)).contains("\x1b]11;?"), "nor does a viewer's");
    type_in(&mut h, a, "\x1b[?997;2n");
    assert!(text(&h.sent(a)).contains("\x1b]10;?\x1b\\\x1b]11;?\x1b\\"));
    type_in(&mut h, a, "\x1b]10;rgb:1c1c/1c1c/1c1c\x1b\\\x1b]11;rgb:ffff/ffff/ffff\x1b\\");
    let sent = h.holder_sent();
    let told: Vec<&Control> = controls(&sent).into_iter().filter(|c| matches!(c, Control::Colors(_))).collect();
    assert_eq!(told.last(), Some(&&Control::Colors(colours("rgb:1c1c/1c1c/1c1c", "rgb:ffff/ffff/ffff"))));
    assert!(!sent.iter().any(|o| matches!(o, Out::Write(_))), "nothing typed: {sent:?}");
}

// ---- the agent link: test/unit/agent.test.js -------------------------------------------------------------------------

fn pointed(h: &mut H) -> Vec<String> {
    h.effects().into_iter().filter_map(|e| if let Effect::PointAgent(t) = e { Some(t) } else { None }).collect()
}

fn agent_session() -> H {
    let mut h = H::new(&json!({ "agent": "/run/agent.sock" }), false);
    h.start(&hello(1, (0, 0)));
    h.effects();
    h
}

#[test]
fn the_agent_link_follows_the_newest_terminal_and_falls_back_as_they_leave() {
    let mut h = agent_session();
    let c1 = h.attach_as(80, 24, None, None, Some("/one"), false);
    let c2 = h.attach_as(80, 24, None, None, Some("/two"), false);
    assert_eq!(pointed(&mut h), ["/one", "/two"]);
    h.event(Event::Closed(c1));
    assert_eq!(pointed(&mut h), Vec::<String>::new(), "that was not the one in use");
    let c3 = h.attach_as(80, 24, None, None, Some("/three"), false);
    h.event(Event::Closed(c3));
    assert_eq!(pointed(&mut h), ["/three", "/two"]);
    h.event(Event::Closed(c2));
    assert_eq!(pointed(&mut h), Vec::<String>::new(), "nobody left to take over: better a stale agent than none");
}

#[test]
fn a_terminal_without_an_agent_or_with_an_odd_one_changes_nothing() {
    let mut h = agent_session();
    let long = format!("/{}", "x".repeat(2000));
    for odd in [None, Some(""), Some("relative/path"), Some(long.as_str()), Some("/run/agent.sock")] {
        h.attach_as(80, 24, None, None, odd, false);
    }
    h.attach_as(80, 24, None, None, Some("/watching"), true);
    assert_eq!(pointed(&mut h), Vec::<String>::new(), "a viewer is watching, not lending its keys");
}

#[test]
fn pointing_the_link_replaces_it_whole_and_leaves_nothing_beside_it() {
    let d = dir();
    let link = d.0.join("agent.sock");
    std::os::unix::fs::symlink("/first", &link).unwrap();
    nmux_server::run::point_agent(&link, "/one").unwrap();
    assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("/one"));
    let names: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["agent.sock"]);
}

// ---- nmux's bar and the day lines: test/unit/ambient.test.js ----------------------------------------------------------

const QUIET_MS: u64 = 1500;

/// A session named `api` on a 60 by 20 pty, at 23:59:30 UTC on 1 November 2026.
fn ambient(overlay: &Value) -> H {
    ambient_with(overlay, &json!({}))
}

/// The same, with this `stream` section: `{ "repaint": true }` for a program that repaints, on a fixed emulator.
fn ambient_with(overlay: &Value, stream: &Value) -> H {
    ambient_of(&json!({ "overlay": overlay, "stream": stream }))
}

/// The same, with this configuration.
fn ambient_of(config: &Value) -> H {
    // no pings: here nothing writes them out as they come, and a terminal with something queued is not drawn into
    let mut quiet = json!({ "name": "api", "pty": { "cols": 60, "rows": 20 }, "timers": { "holderPingMs": 10_000_000 },
        "config": config });
    quiet["config"]["clients"] = json!({ "pingMs": 10_000_000 });
    let mut h = H::new(&quiet, false);
    h.now = Now { time: Time::from_ms(1000), wall_ms: 1_793_577_570_000 };
    let mut hello60 = hello(1, (0, 0));
    hello60.pty = Size { cols: 60, rows: 20 };
    hello60.resize_log = vec![Resized { offset: 0, cols: 60, rows: 20 }];
    h.start(&hello60);
    h
}

/// A terminal 60 wide that has joined, and what it shows: with `bar`, one with nmux's bar on the row below its 20.
fn attached(h: &mut H, bar: bool) -> (ConnId, nmux_term::Terminal) {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 60,
        rows: 20,
        cursor_row: 20,
        pid: 1,
        flags: Flags { bar: bar.then_some(true), truecolor: Some(true), buttons: Some(true), ..Flags::default() },
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    let mut term = nmux_term::Terminal::new(60, if bar { 21 } else { 20 }, 1000);
    seen(h, conn, &mut term);
    (conn, term)
}

/// What the terminal was sent, its output written into `term`.
fn seen(h: &mut H, conn: ConnId, term: &mut nmux_term::Terminal) -> Vec<Out> {
    let got = h.sent(conn);
    for o in &got {
        if let Out::Output(b) = o {
            term.write(b);
        }
    }
    got
}

fn screen_lines(term: &nmux_term::Terminal) -> Vec<String> {
    let b = term.normal();
    (b.base_y()..b.len()).map(|y| b.line_text(y, true, 0, None).unwrap_or_default()).collect()
}

/// Every line of the normal buffer, scrollback first.
fn all_lines(term: &nmux_term::Terminal) -> Vec<String> {
    let b = term.normal();
    (0..b.len()).map(|y| b.line_text(y, true, 0, None).unwrap_or_default()).collect()
}

/// The screen's row `y`, 0-based.
fn row(term: &nmux_term::Terminal, y: usize) -> String {
    screen_lines(term).get(y).cloned().unwrap_or_default()
}

/// The program's output, to the session and to a terminal that shows exactly what it printed, at `offset`.
fn prints(h: &mut H, offset: &mut u64, plain: &mut nmux_term::Terminal, text: &str) {
    h.data(*offset, text);
    plain.write(text.as_bytes());
    *offset += text.len() as u64;
}

#[test]
fn a_new_day_starts_with_a_line_above_a_screen_that_is_otherwise_as_it_was() {
    let mut h = ambient(&json!({ "dayLines": true, "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, false);
    h.data(0, "$ ls\r\na  b  c\r\n$ ");
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 500); // 23:59: the day is noted, and nothing more
    seen(&mut h, c, &mut term);
    let before = screen_lines(&term);
    h.tick(60_000); // the next day
    let got = seen(&mut h, c, &mut term);
    assert!(text(&got).contains("── Monday 2 November 2026 · UTC · api ──"), "a line for the new day");
    assert_eq!(screen_lines(&term), before, "the screen is as it was");
    let b = term.normal();
    let scrollback: Vec<String> =
        (0..b.base_y()).filter_map(|y| b.line_text(y, true, 0, None)).filter(|l| !l.is_empty()).collect();
    assert_eq!(scrollback.iter().filter(|l| l.starts_with("── Monday")).count(), 1);
    h.tick(QUIET_MS + 1000);
    assert!(!text(&seen(&mut h, c, &mut term)).contains("── "), "once a day");
}

#[test]
fn the_bar_goes_on_the_row_below_the_session_and_the_cursor_and_the_region_are_as_the_program_left_them() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    let bar = row(&term, 20);
    assert!(
        bar.starts_with("▐ nmux ▌ api ")
            && bar.contains("^\\ d detach")
            && bar.trim_end().ends_with("Sun 1 Nov · 23:59 UTC"),
        "{bar:?}"
    );
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, "$ ls\r\na  b\r\n\x1b[1;32m$ ");
    seen(&mut h, c, &mut term);
    h.tick(1000);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 20), bar, "the same minute: nothing new to say");
    prints(&mut h, &mut offset, &mut plain, &"x\r\n".repeat(40));
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 20), bar, "what scrolls goes above it, and it stays");
    assert_eq!(all_lines(&term).iter().filter(|l| l.contains("nmux ▌")).count(), 1, "none of it in the scrollback");
    assert_eq!(screen_lines(&term)[..20], screen_lines(&plain)[..20], "and above it, what the program printed");
}

#[test]
fn the_line_drawing_set_insert_mode_and_origin_mode_are_put_back_after_the_bar() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, "\x1b[5;10r\x1b[?6h\x1b[4h\x1b(0abc\x1b[2;3H\x1b[2J");
    seen(&mut h, c, &mut term);
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert!(row(&term, 20).contains("nmux"), "the bar, in letters, after the screen was cleared");
    prints(&mut h, &mut offset, &mut plain, "qq\x1b[1;1Hz");
    seen(&mut h, c, &mut term);
    assert_eq!(
        screen_lines(&term)[..20],
        screen_lines(&plain)[..20],
        "what the program drew after the bar is as it drew it"
    );
}

#[test]
fn the_bar_is_drawn_again_when_what_it_says_changes_and_not_otherwise() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ ");
    seen(&mut h, c, &mut term);
    h.tick(5000);
    assert!(text(&seen(&mut h, c, &mut term)).is_empty(), "the same minute");
    h.tick(30_000);
    seen(&mut h, c, &mut term);
    assert!(
        row(&term, 20).trim_end().ends_with("Mon 2 Nov · 00:00 UTC"),
        "a new minute, and a new day: {:?}",
        row(&term, 20)
    );
}

#[test]
fn a_screen_cleared_under_it_gets_the_bar_back_a_moment_later() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ \x1b[H\x1b[2J$ ");
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 20), "", "the clear took it");
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert!(row(&term, 20).contains("nmux"), "it is back");
}

#[test]
fn a_terminal_that_changed_size_has_its_screen_written_over_and_the_bar_drawn() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ ls\r\na  b\r\n$ ");
    seen(&mut h, c, &mut term);
    h.say(c, &Control::Redraw);
    h.tick(100);
    let got = text(&seen(&mut h, c, &mut term));
    assert!(got.contains("\x1b[3;1H\x1b[2K$ "), "the screen written over: {got:?}");
    assert!(got.contains("\x1b[21;1H") && got.contains("nmux"), "then the bar");
}

#[test]
fn a_program_that_repaints_has_the_bar_drawn_after_a_change_of_size_and_its_screen_left_to_it() {
    let mut h = ambient_with(&json!({ "timeZone": "UTC" }), &json!({ "repaint": true }));
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ ls\r\na  b\r\n$ ");
    seen(&mut h, c, &mut term);
    h.say(c, &Control::Resize { cols: 50, rows: 15, bar: Some(true), over: None });
    h.tick(300);
    h.holder_control(&Control::Resized(Resized { offset: 14, cols: 50, rows: 15 }));
    h.tick(300);
    assert!(!text(&seen(&mut h, c, &mut term)).contains("\x1b[16;1H"), "not before the program has repainted");
    h.data(14, "\x1b[H\x1b[2K$ ls\x1b[1B\x1b[2K"); // its repaint, for the new size
    h.tick(300);
    let got = text(&seen(&mut h, c, &mut term));
    assert!(!got.contains("\x1b[3;1H\x1b[2K"), "the screen is the program's to repaint: {got:?}");
    assert!(got.contains("\x1b[16;1H") && got.contains("nmux"), "the bar, on the new last row: {got:?}");
}

#[test]
fn a_terminal_bigger_than_the_session_has_its_bar_drawn_on_its_own_last_row_after_it_changes_size() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (a, mut aterm) = attached(&mut h, true);
    h.data(0, "$ ls\r\na  b\r\n$ ");
    seen(&mut h, a, &mut aterm);
    let small = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 50,
        rows: 15,
        cursor_row: 15,
        pid: 2,
        ..Hello::default()
    };
    h.say(small, &Control::Hello(hello));
    h.tick(300);
    assert!(
        h.holder_sent()
            .iter()
            .any(|o| matches!(o, Out::Control(c) if matches!(**c, Control::Resize { cols: 50, rows: 15, .. }))),
        "the session takes the smaller terminal's size"
    );
    h.holder_control(&Control::Resized(Resized { offset: 14, cols: 50, rows: 15 }));
    h.tick(300);
    seen(&mut h, a, &mut aterm);
    assert!(row(&aterm, 20).contains("nmux"), "the bar is drawn again when the pty changes size");
    aterm.resize(60, 25);
    h.say(a, &Control::Resize { cols: 60, rows: 24, bar: Some(true), over: None }); // a taller terminal, still above the session
    h.tick(300);
    let got = text(&seen(&mut h, a, &mut aterm));
    assert!(got.contains("\x1b[25;1H") && got.contains("nmux"), "the bar on its new last row: {got:?}");
    let shown = screen_lines(&aterm);
    assert_eq!(shown[..9], [""; 9], "above the session");
    assert_eq!(shown[9..12], ["$ ls", "a  b", "$ "], "which is on the last of its rows");
    assert_eq!((aterm.normal().cursor_x(), aterm.normal().cursor_y()), (2, 11), "with the cursor");
}

/// A terminal 60 by 20 that has joined with nmux's bar over the session's last row, and what it shows.
fn attached_over(h: &mut H) -> (ConnId, nmux_term::Terminal) {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 60,
        rows: 20,
        cursor_row: 20,
        pid: 1,
        flags: Flags { over: Some(true), truecolor: Some(true), buttons: Some(true), ..Flags::default() },
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    let mut term = nmux_term::Terminal::new(60, 20, 1000);
    seen(h, conn, &mut term);
    (conn, term)
}

#[test]
fn the_bar_goes_over_the_last_row_an_agent_leaves_empty_and_none_of_it_reaches_the_scrollback() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached_over(&mut h);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    // an agent's frame, its cursor parked on the row below it
    prints(
        &mut h,
        &mut offset,
        &mut plain,
        &format!("{}\x1b[1;36m> \x1b[0mtype here\r\n  ? for shortcuts\r\n", "said\r\n".repeat(30)),
    );
    seen(&mut h, c, &mut term);
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&plain, 19), "", "the program leaves its last row empty");
    let bar = row(&term, 19);
    assert!(bar.starts_with("▐ nmux ▌ api ") && bar.trim_end().ends_with("23:59 UTC"), "the bar is on it: {bar:?}");
    assert_eq!(screen_lines(&term)[..19], screen_lines(&plain)[..19], "above it, what the program printed");
    // the agent redraws its frame and the output scrolls, as it does while it works
    for i in 0..5 {
        prints(
            &mut h,
            &mut offset,
            &mut plain,
            &format!("\x1b[2K\x1b[1A\x1b[2K\x1b[1A\x1b[2Kline {i}\r\n> \r\n  ? for shortcuts\r\n"),
        );
        let got = text(&seen(&mut h, c, &mut term));
        assert!(got.contains("nmux"), "drawn again with the output itself, not a moment later: {got:?}");
        assert_eq!(row(&term, 19), bar);
    }
    assert_eq!(
        screen_lines(&term)[..19],
        screen_lines(&plain)[..19],
        "the output did to the terminal what it did to the program's"
    );
    assert_eq!(all_lines(&term).iter().filter(|l| l.contains("nmux ▌")).count(), 1, "none of it in the scrollback");
    let scrollback = |t: &nmux_term::Terminal| {
        all_lines(t)[..t.normal().base_y()].iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>()
    };
    assert_eq!(scrollback(&term), scrollback(&plain), "what went up into the scrollback is the program's");
}

/// Row `y` of the screen the terminal is on, 0-based.
fn shown_row(term: &nmux_term::Terminal, y: usize) -> String {
    let b = if term.alternate_active() { term.alternate() } else { term.normal() };
    b.line_text(b.base_y() + y, true, 0, None).unwrap_or_default()
}

#[test]
fn the_bar_steps_aside_for_the_last_row_of_a_full_screen_program() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached_over(&mut h);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, "$ edit\r\n");
    seen(&mut h, c, &mut term);
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert!(shown_row(&term, 19).contains("nmux"));
    prints(
        &mut h,
        &mut offset,
        &mut plain,
        "\x1b[?1049h\x1b[H\x1b[2J a draft\x1b[20;1H Enter use it · Esc keep it\x1b[1;2H",
    );
    seen(&mut h, c, &mut term);
    h.tick(1000);
    seen(&mut h, c, &mut term);
    assert_eq!(shown_row(&term, 19), " Enter use it · Esc keep it", "the program's last row is its own");
    prints(&mut h, &mut offset, &mut plain, "\x1b[?1049l");
    seen(&mut h, c, &mut term);
    assert!(shown_row(&term, 19).contains("nmux"), "back on the main screen, with its last row empty");
}

#[test]
fn in_an_emulator_of_a_fixed_size_the_terminal_keeps_the_cursor_through_the_bar_and_the_bar_never_goes_over_a_row() {
    let at = |t: &nmux_term::Terminal| (t.normal().cursor_y(), t.normal().cursor_x());
    // a line as wide as the pty wraps in the terminal and not in the emulator, so the emulator has the cursor a row too high
    let wrapped = format!("top\r\n{}wrapped\r\n> prompt\x1b[1A\x1b[3C\x1b[1;32m", "x".repeat(60));
    let mut h = ambient_with(&json!({ "timeZone": "UTC" }), &json!({ "repaint": true }));
    let (c, mut term) = attached(&mut h, true);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, &wrapped);
    seen(&mut h, c, &mut term);
    h.say(c, &Control::Redraw);
    h.tick(100);
    let got = text(&seen(&mut h, c, &mut term));
    assert!(
        got.contains("\x1b7") && got.contains("\x1b8") && got.contains("nmux"),
        "the bar, between DECSC and DECRC: {got:?}"
    );
    assert_eq!(at(&term), at(&plain), "the cursor where the terminal had it");
    prints(&mut h, &mut offset, &mut plain, "ok");
    seen(&mut h, c, &mut term);
    assert_eq!(screen_lines(&term)[..20], screen_lines(&plain)[..20], "and the pen with it");

    let mut h = ambient_with(&json!({ "timeZone": "UTC" }), &json!({ "repaint": true }));
    let (c, mut term) = attached_over(&mut h);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, &wrapped);
    seen(&mut h, c, &mut term);
    h.tick(2000);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 19), "", "it cannot say which of its rows is the terminal's last");
    assert_eq!(screen_lines(&term), screen_lines(&plain));
}

#[test]
fn the_bar_steps_aside_while_the_session_has_something_on_its_last_row_and_is_back_once_it_is_empty() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached_over(&mut h);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, "$ ls\r\na  b\r\n");
    seen(&mut h, c, &mut term);
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert!(row(&term, 19).contains("nmux"));
    prints(&mut h, &mut offset, &mut plain, "\x1b7\x1b[20;1H\x1b[44mthe program's own\x1b[0m\x1b8");
    seen(&mut h, c, &mut term);
    h.tick(1000);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 19), "the program's own", "the row is the program's while it has something on it");
    prints(&mut h, &mut offset, &mut plain, "x");
    seen(&mut h, c, &mut term);
    assert_eq!(screen_lines(&term), screen_lines(&plain), "and the cursor went back where the program had it");
    prints(&mut h, &mut offset, &mut plain, "\x1b7\x1b[20;1H\x1b[2K\x1b8");
    seen(&mut h, c, &mut term);
    assert!(row(&term, 19).contains("nmux"), "empty again, it has the bar");
    h.say(c, &Control::Resize { cols: 60, rows: 20, bar: Some(false), over: Some(false) });
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 19), "", "turned off, the row is given back as the program has it");
    prints(&mut h, &mut offset, &mut plain, "y");
    seen(&mut h, c, &mut term);
    assert_eq!(screen_lines(&term), screen_lines(&plain));
}

#[test]
fn welcome_says_the_bar_is_drawn_to_a_terminal_that_asked_for_it_and_to_no_other() {
    for bar in [true, false] {
        let mut h = ambient(&json!({ "timeZone": "UTC" }));
        let conn = h.conn();
        let flags = Flags { bar: bar.then_some(true), ..Flags::default() };
        let hello = Hello {
            proto: CTL_PROTO,
            role: "attach".into(),
            cols: 60,
            rows: 20,
            cursor_row: 20,
            pid: 1,
            flags,
            ..Hello::default()
        };
        h.say(conn, &Control::Hello(hello));
        let welcome = h.sent(conn).into_iter().find_map(|o| match o {
            Out::Control(c) => match *c {
                Control::Welcome(w) => Some(w),
                _ => None,
            },
            Out::Output(_) | Out::Write(_) => None,
        });
        assert_eq!(welcome.expect("a welcome").bar, bar.then_some(true));
    }
}

/// A session whose bar is of buttons, with two for it, and one more while another terminal is attached.
fn with_buttons() -> H {
    ambient_of(&json!({
        "overlay": { "timeZone": "UTC", "buttons": true },
        "keys": { "leader": null, "bindings": {},
            "direct": { "C-z": "detach", "M-m": "buttons", "M-k": "kick-others", "M-r": "read" },
            "tips": { "buttons": "click", "detach": "detach", "read": "read", "kick-others": "kick" } },
    }))
}

/// Where a terminal was last told its buttons are, by what they do, if it was.
fn told(outs: &[Out]) -> Option<Vec<String>> {
    controls(outs).into_iter().rev().find_map(|c| match c {
        Control::ButtonsAt { buttons } => Some(buttons.iter().map(|b| b.action.clone()).collect()),
        _ => None,
    })
}

fn pointer(on: bool, at: Option<&str>) -> Control {
    Control::Buttons { on, at: at.map(str::to_owned), held: None }
}

#[test]
fn a_bar_of_buttons_says_at_once_where_the_mouse_is_and_tells_the_terminal_where_they_are_when_that_changes() {
    let mut h = with_buttons();
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ ls\r\n$ ");
    h.tick(100);
    let got = seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 20).trim_end(), " nmux  api · 23:59    click  Alt+M   detach ^Z▕ read Alt+R");
    assert_eq!(told(&got), None, "it has not asked");

    h.say(c, &pointer(true, None));
    let got = seen(&mut h, c, &mut term);
    assert_eq!(told(&got).unwrap(), ["buttons", "detach", "read"]);
    assert!(row(&term, 20).contains("   Esc ✕   detach ^Z▕ read"), "{:?}", row(&term, 20));
    let Some(Control::ButtonsAt { buttons }) = controls(&got).into_iter().next() else { panic!("{got:?}") };
    let colour = |term: &nmux_term::Terminal, col: u32| {
        let mut line = nmux_term::LineBuf::new();
        let b = term.normal();
        assert!(b.read_line(b.base_y() + 20, &mut line));
        line.cell(col as usize - 1).attr.bg
    };
    let (detach, read) = (buttons[1].from + 1, buttons[2].to - 1);
    // a light goes over them, picture by picture, and is gone in no time
    assert_ne!(colour(&term, detach), colour(&term, read));
    let mut pictures = 1;
    for _ in 0..10 {
        h.tick(35);
        pictures += usize::from(!seen(&mut h, c, &mut term).is_empty());
    }
    assert_eq!(pictures, 6, "five of the light, and one without it");
    assert_eq!(colour(&term, detach), colour(&term, read));

    h.say(c, &pointer(true, Some("read")));
    let got = seen(&mut h, c, &mut term);
    assert!(told(&got).is_none(), "they are where they were");
    assert_ne!(colour(&term, detach), colour(&term, read));
    assert_eq!((term.normal().cursor_x(), term.normal().cursor_y()), (2, 1), "the cursor is the program's");
    let mut shades = vec![colour(&term, read)];
    for _ in 0..10 {
        h.tick(35);
        if !seen(&mut h, c, &mut term).is_empty() {
            shades.push(colour(&term, read));
        }
    }
    assert_eq!(shades.len(), 3, "it comes to its own colour in two steps");
    assert!(shades[0] != shades[1] && shades[1] != shades[2]);

    let (_other, _) = attached(&mut h, false);
    h.tick(1000);
    assert_eq!(told(&seen(&mut h, c, &mut term)).unwrap(), ["buttons", "detach", "read", "kick-others"]);

    h.say(c, &pointer(false, None));
    let got = seen(&mut h, c, &mut term);
    assert!(told(&got).is_none());
    assert!(row(&term, 20).contains(" Alt+M   detach▕ read▕ kick"), "{:?}", row(&term, 20));
}

#[test]
fn when_a_terminal_last_left_is_kept_and_a_session_taken_over_is_as_old_as_it_was() {
    let left = |h: &mut H| {
        let k = h.control();
        res(&h.req(k, "STATUS", json!({}))).and_then(|r| r.data).unwrap_or_default()["lastDetachedAt"].clone()
    };
    let records = |h: &mut H| -> Vec<_> {
        let written = h.effects().into_iter();
        written.filter_map(|e| if let Effect::WriteState(doc) = e { Some(doc) } else { None }).collect()
    };
    let kept = json!({ "stateFile": "/nowhere/state.json" });
    let mut h = H::new(&kept, false);
    h.start(&hello(1, (0, 0)));
    let c = h.attach_as(80, 24, None, None, None, false);
    assert_eq!(left(&mut h), Value::Null, "none has yet");
    h.tick(5000);
    h.event(Event::Closed(c));
    let when = left(&mut h);
    assert_eq!(when, nmux_time::iso(h.now.wall_ms));
    h.tick(5000);
    assert_eq!(records(&mut h).last().unwrap()["lastDetachedAt"], when);

    let since = nmux_time::iso(1_793_000_000_000);
    let record = json!({ "lifecycle": "RUNNING", "lifecycleSince": since, "lastDetachedAt": when });
    let mut next = H::after(&kept, true, Some(record.clone()));
    next.start(&hello(1, (0, 0)));
    assert_eq!(left(&mut next), when);
    let last = records(&mut next).pop().unwrap();
    assert_eq!((&last["lifecycle"], &last["lifecycleSince"]), (&json!("RUNNING"), &json!(since)));

    // a session started anew is not
    let mut anew = H::after(&kept, false, Some(record));
    anew.start(&hello(1, (0, 0)));
    assert_eq!(left(&mut anew), when, "but when it was last left is about the session");
    assert_ne!(records(&mut anew).pop().unwrap()["lifecycleSince"], json!(since));
}

#[test]
fn a_client_from_before_there_were_buttons_is_told_to_attach_again_and_not_of_the_key_for_them() {
    let mut h = with_buttons();
    let conn = h.conn();
    let flags = Flags { bar: Some(true), truecolor: Some(true), ..Flags::default() };
    let role = "attach".into();
    let hello = Hello { proto: CTL_PROTO, role, cols: 60, rows: 20, cursor_row: 20, pid: 1, flags, ..Hello::default() };
    h.say(conn, &Control::Hello(hello));
    h.tick(1000);
    let mut term = nmux_term::Terminal::new(60, 21, 1000);
    seen(&mut h, conn, &mut term);
    assert!(row(&term, 20).contains("detach ^Z") && !row(&term, 20).contains("Alt+M"), "{:?}", row(&term, 20));
    assert!(row(&term, 20).starts_with(" nmux  ↻ Attach again  "), "{:?}", row(&term, 20));
    h.tick(60_000);
    seen(&mut h, conn, &mut term);
    assert!(row(&term, 20).starts_with(" nmux  ↻ Attach again  "), "it stays: {:?}", row(&term, 20));
}

#[test]
fn the_bar_of_the_terminal_that_has_the_others_sent_away_says_so_for_a_while() {
    let mut h = ambient_of(&json!({
        "overlay": { "timeZone": "UTC", "buttons": true },
        "keys": { "leader": null, "bindings": {}, "direct": { "C-z": "detach" }, "tips": { "detach": "detach" } },
    }));
    let (c, mut term) = attached(&mut h, true);
    let others: Vec<ConnId> = (0..2).map(|_| attached(&mut h, true).0).collect();
    h.tick(1000);
    seen(&mut h, c, &mut term);
    let asks = h.control();
    let listed = res(&h.req(asks, "CLIENTS", json!({}))).and_then(|r| r.data).unwrap_or_default();
    let me = listed["clients"][0]["id"].clone(); // the first that came
    h.req(asks, "KICK", json!({ "allExcept": [me], "by": "a key" }));
    for conn in others {
        h.sent(conn);
        h.event(Event::Closed(conn));
    }
    h.tick(100);
    seen(&mut h, c, &mut term);
    assert!(row(&term, 20).starts_with(" nmux  ✓ Detached 2 terminals  "), "{:?}", row(&term, 20));
    h.tick(4000);
    seen(&mut h, c, &mut term);
    assert!(row(&term, 20).starts_with(" nmux  api · "), "{:?}", row(&term, 20));
    // with nobody to send away there is nothing to say
    h.req(asks, "KICK", json!({ "allExcept": [me], "by": "a key" }));
    h.tick(100);
    assert_eq!(seen(&mut h, c, &mut term), []);
}

#[test]
fn a_mouse_that_comes_to_a_button_at_once_puts_the_light_out_and_so_does_giving_it_back() {
    for next in [pointer(true, Some("read")), pointer(false, None)] {
        let mut h = with_buttons();
        let (c, mut term) = attached(&mut h, true);
        h.tick(100);
        seen(&mut h, c, &mut term);
        h.say(c, &pointer(true, None));
        h.say(c, &next);
        assert_ne!(seen(&mut h, c, &mut term), []);
        h.tick(500);
        assert!(seen(&mut h, c, &mut term).is_empty(), "{next:?}: it is as it stays");
    }
}

#[test]
fn a_terminal_that_says_its_font_is_a_nerd_font_gets_round_ends_and_its_icons_and_another_the_usual_ones() {
    let mut h = ambient_of(&json!({
        "overlay": { "timeZone": "UTC", "buttons": true },
        "keys": { "leader": null, "bindings": {}, "direct": { "C-z": "detach" }, "tips": { "detach": "detach" },
            "icons": { "detach": "<" }, "nerdIcons": { "detach": "\u{f0343}" } },
    }));
    let (first, mut square) = attached(&mut h, true);
    let conn = h.conn();
    let flags = Flags { bar: Some(true), nerd_font: Some(true), buttons: Some(true), ..Flags::default() };
    let role = "attach".into();
    let hello = Hello { proto: CTL_PROTO, role, cols: 60, rows: 20, cursor_row: 20, pid: 1, flags, ..Hello::default() };
    h.say(conn, &Control::Hello(hello));
    h.tick(100);
    let mut round = nmux_term::Terminal::new(60, 21, 1000);
    seen(&mut h, conn, &mut round);
    h.tick(1000);
    seen(&mut h, conn, &mut round);
    assert!(row(&round, 20).starts_with("\u{e0b6}nmux\u{e0b4} api"), "{:?}", row(&round, 20));
    assert!(row(&round, 20).contains("\u{e0b6}\u{f0343} detach ^Z\u{e0b4}"), "{:?}", row(&round, 20));
    seen(&mut h, first, &mut square);
    assert!(row(&square, 20).starts_with(" nmux  api"), "{:?}", row(&square, 20));
    assert!(row(&square, 20).contains(" < detach ^Z "), "{:?}", row(&square, 20));
}

#[test]
fn buttons_with_the_mouse_stay_over_a_last_row_with_something_on_it_which_is_back_after_them() {
    let mut h = with_buttons();
    let (c, mut term) = attached_over(&mut h);
    let (mut offset, mut plain) = (0, nmux_term::Terminal::new(60, 20, 1000));
    prints(&mut h, &mut offset, &mut plain, "\x1b[20;1H\x1b[1;32mits own\x1b[0m row\x1b[1;1H");
    h.tick(1100);
    seen(&mut h, c, &mut term);
    assert_eq!(row(&term, 19), "its own row", "the bar has stepped aside");
    h.say(c, &pointer(true, None));
    assert_eq!(told(&seen(&mut h, c, &mut term)).unwrap(), ["buttons", "detach", "read"]);
    assert!(row(&term, 19).contains(" Esc ✕  "), "{:?}", row(&term, 19));
    // output goes on meanwhile, and does to the terminal what it does to the program's
    prints(&mut h, &mut offset, &mut plain, "\x1b[20;1H\nmore\x1b[1;1H");
    seen(&mut h, c, &mut term);
    assert!(row(&term, 19).contains(" Esc ✕  "));
    assert_eq!(screen_lines(&term)[..19], screen_lines(&plain)[..19]);
    h.say(c, &pointer(false, None));
    seen(&mut h, c, &mut term);
    assert_eq!(screen_lines(&term), screen_lines(&plain));
    assert_eq!(all_lines(&term).iter().filter(|l| l.contains("detach")).count(), 0, "none of it is left anywhere");
}

#[test]
fn a_terminal_that_shows_too_little_of_the_session_for_a_bar_is_told_there_are_no_buttons() {
    let mut h = with_buttons();
    let c = h.conn();
    let flags = Flags { over: Some(true), view: Some(true), ..Flags::default() };
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols: 60,
        rows: 10,
        cursor_row: 10,
        pid: 1,
        flags,
        ..Hello::default()
    };
    h.say(c, &Control::Hello(hello));
    h.tick(100);
    h.sent(c);
    h.say(c, &pointer(true, None));
    assert_eq!(told(&h.sent(c)).unwrap(), [] as [String; 0]);
}

#[test]
fn a_bar_that_is_not_of_buttons_takes_no_notice_of_the_mouse_and_welcome_says_which_it_is() {
    let mut h = ambient(&json!({ "timeZone": "UTC" }));
    let (c, mut term) = attached(&mut h, true);
    h.tick(100);
    seen(&mut h, c, &mut term);
    h.say(c, &pointer(true, None));
    assert!(seen(&mut h, c, &mut term).is_empty(), "nothing comes of it");
    let welcomed = |h: &mut H| {
        let conn = h.conn();
        let flags = Flags { over: Some(true), ..Flags::default() };
        let role = "attach".into();
        let hello =
            Hello { proto: CTL_PROTO, role, cols: 60, rows: 20, cursor_row: 20, pid: 1, flags, ..Hello::default() };
        h.say(conn, &Control::Hello(hello));
        let sent = h.sent(conn);
        let welcome =
            controls(&sent).into_iter().find_map(|c| if let Control::Welcome(w) = c { Some(w) } else { None });
        welcome.expect("a welcome").buttons
    };
    assert_eq!(welcomed(&mut h), None);
    assert_eq!(welcomed(&mut with_buttons()), Some(true));
}

#[test]
fn a_program_that_repaints_gets_its_day_line_too_with_the_screen_and_the_bar_as_they_were() {
    let mut h = ambient_with(&json!({ "dayLines": true, "timeZone": "UTC" }), &json!({ "repaint": true }));
    let (c, mut term) = attached(&mut h, true);
    h.data(0, "$ ls\r\na  b  c\r\n$ ");
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 500); // 23:59: the day is noted, and nothing more
    seen(&mut h, c, &mut term);
    let before = screen_lines(&term);
    h.tick(60_000); // the next day: the bar says so first
    let mut got = text(&seen(&mut h, c, &mut term));
    h.tick(1000); // and the line follows, once that has gone out
    got.push_str(&text(&seen(&mut h, c, &mut term)));
    assert!(got.contains("── Monday 2 November 2026 · UTC · api ──"), "a line for the new day: {got:?}");
    assert_eq!(screen_lines(&term)[..20], before[..20], "the screen is as it was");
    assert!(row(&term, 20).contains("nmux"), "and the bar under it");
    let b = term.normal();
    let scrollback: Vec<String> =
        (0..b.base_y()).filter_map(|y| b.line_text(y, true, 0, None)).filter(|l| !l.is_empty()).collect();
    assert_eq!(scrollback.iter().filter(|l| l.starts_with("── Monday")).count(), 1, "{scrollback:?}");
    assert!(!scrollback.iter().any(|l| l.contains("▐ nmux")), "no bar in the scrollback: {scrollback:?}");
}

#[test]
fn a_time_zone_the_c_library_takes_and_intl_does_not_is_no_reason_to_stop() {
    let mut h = ambient(&json!({ "dayLines": true, "timeZone": ":/etc/localtime" }));
    let (_, term) = attached(&mut h, true);
    assert!(row(&term, 20).contains("nmux"));
}

// ---- pausing, and joins held open: the end of test/integration/plain-session.test.js --------------------------------

/// A session with a floor, whose joins go out `chunk` bytes at a time: one is held open until its terminal is said to
/// have read what was queued, as a slow terminal holds one.
fn floored(chunk: usize) -> H {
    let size =
        json!({ "floorCols": 50, "hardMinCols": 40, "floorRows": 15, "shrinkDebounceMs": 10, "growDebounceMs": 10 });
    let mut h = H::new(&json!({ "config": { "size": size, "snapshot": { "chunkBytes": chunk } } }), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, "$ printf 'a line long enough that a join of it takes several pieces'\r\n");
    h.holder_sent();
    h
}

/// The phase of the one terminal, as `nmux clients` says it.
fn phase(h: &mut H, k: ConnId) -> String {
    let listed = res(&h.req(k, "CLIENTS", json!({}))).and_then(|r| r.data).unwrap_or_default();
    listed["clients"][0]["phase"].as_str().unwrap_or_default().to_owned()
}

/// What a terminal is sent while it reads everything as it comes, until `done` says it has had enough.
fn read_until(h: &mut H, c: ConnId, done: impl Fn(&mut H, &[Out]) -> bool) -> Vec<Out> {
    let mut got = Vec::new();
    for _ in 0..10_000 {
        got.extend(h.sent(c));
        if done(h, &got) {
            break;
        }
        h.event(Event::Drained(c));
        h.tick(1);
    }
    got
}

#[test]
fn a_client_below_the_floor_stays_paused_whatever_it_asks_for() {
    let mut h = floored(65_536);
    let c = h.attach(80, 24, None, None);
    let k = h.control();
    h.sent(c);
    h.say(c, &Control::Resize { cols: 30, rows: 10, bar: None, over: None });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.say(c, &Control::Resync { alt: None, skipped: None, keyboard: None });
    h.holder_control(&Control::Gap { from: 70, to: 170 });
    h.tick(100);
    assert_eq!(phase(&mut h, k), "PAUSED");
    assert!(!controls(&h.sent(c)).iter().any(|m| matches!(m, Control::SnapshotBegin { .. })), "nothing was joined");
    h.say(c, &Control::Resize { cols: 80, rows: 24, bar: None, over: None });
    read_until(&mut h, c, |_, got| controls(got).iter().any(|m| matches!(m, Control::SnapshotEnd)));
    assert_eq!(phase(&mut h, k), "LIVE", "growing back joins it again");
}

#[test]
fn what_passes_while_a_client_is_paused_in_a_join_is_made_up_for_when_it_grows_back() {
    let mut h = floored(16);
    let c = h.attach(80, 24, None, None);
    let k = h.control();
    assert_eq!(phase(&mut h, k), "JOINING", "held open: its terminal has not read the first piece");
    h.say(c, &Control::Resize { cols: 30, rows: 10, bar: None, over: None });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.data(70, "during-2\r\n");
    h.say(c, &Control::Resize { cols: 80, rows: 24, bar: None, over: None });
    assert_eq!(phase(&mut h, k), "JOINING", "the join is taken up again");
    let got = read_until(&mut h, c, |h, got| text(got).contains("during-2") && phase(h, k) == "LIVE");
    assert!(text(&got).contains("during-2"), "{:?}", text(&got));
    assert_eq!(phase(&mut h, k), "LIVE");
}

#[test]
fn a_client_that_grows_back_during_a_join_is_still_counted_for_the_size() {
    let mut h = floored(16);
    let c = h.attach(80, 24, None, None);
    let k = h.control();
    h.say(c, &Control::Resize { cols: 30, rows: 10, bar: None, over: None });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.holder_sent();
    h.say(c, &Control::Resize { cols: 70, rows: 20, bar: None, over: None });
    assert_eq!(phase(&mut h, k), "JOINING");
    h.tick(100);
    let sent = h.holder_sent();
    assert!(
        controls(&sent).iter().any(|m| matches!(m, Control::Resize { cols: 70, rows: 20, bar: None, over: None })),
        "the pty follows: {sent:?}"
    );
}

#[test]
fn an_esc_a_control_request_types_reaches_the_program_though_the_client_leaves_at_once() {
    // `nmux send NAME $'\x1b'` leaves as soon as it is answered: its ESC, held for more as a terminal's is, went with it
    let mut h = H::new(&json!({}), false);
    h.start(&hello(1, (0, 0)));
    written(&mut h);
    let c = h.control();
    assert!(res(&h.req(c, "SEND", json!({ "text": "\x1b" }))).is_some_and(|r| r.ok));
    h.event(Event::Closed(c));
    assert_eq!(written(&mut h), "\x1b");
    let k = h.control();
    assert!(res(&h.req(k, "INPUT", json!({ "key": "esc" }))).is_some_and(|r| r.ok));
    h.event(Event::Closed(k));
    assert_eq!(written(&mut h), "\x1b");
}

// ---- sizes: every terminal shows the session, whatever comes, goes and changes size -----------------------------------

/// How a terminal has nmux's bar.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    None,
    Below,
    Over,
}

/// The prompt of an agent, which it draws again by moves relative to its cursor, parked on the row below it.
const PROMPT: [&str; 5] = ["----- prompt", "> ", "-----", "  model", "  mode"];

/// An agent on a pty of its own, and terminals that come and go and change size.
struct World {
    h: H,
    offset: u64,
    /// The agent's pty, as it would be with nothing between: what the session is.
    truth: nmux_term::Terminal,
    terms: Vec<(ConnId, Bar, nmux_term::Terminal)>,
    said: usize,
    /// It goes on saying things while sizes change.
    chatty: bool,
    /// A full-screen program is over it, and it says nothing.
    full: bool,
    done: Vec<String>,
}

impl World {
    fn new(rows: u32) -> Self {
        let quiet = json!({ "name": "api", "pty": { "cols": 60, "rows": rows }, "timers": { "holderPingMs": 10_000_000 },
            "config": { "overlay": { "dayLines": false }, "clients": { "pingMs": 10_000_000, "stallMs": 100_000_000 } } });
        let mut h = H::new(&quiet, false);
        let mut hello60 = hello(1, (0, 0));
        hello60.pty = Size { cols: 60, rows };
        hello60.resize_log = vec![Resized { offset: 0, cols: 60, rows }];
        h.start(&hello60);
        let mut truth = nmux_term::Terminal::new(60, rows as usize, 5000);
        truth.write(format!("{}\x1b[H", "\r\n".repeat(rows as usize)).as_bytes()); // the blank history the server's has
        let mut w =
            Self { h, offset: 0, truth, terms: Vec::new(), said: 0, chatty: false, full: false, done: Vec::new() };
        w.print(&(PROMPT.join("\r\n") + "\r\n"));
        w
    }

    fn print(&mut self, s: &str) {
        self.h.data(self.offset, s);
        self.offset += s.len() as u64;
        self.truth.write(s.as_bytes());
    }

    /// The agent says this many lines above its prompt.
    fn say(&mut self, lines: usize) {
        if self.full {
            return;
        }
        let mut s = String::from("\x1b[2K");
        s.push_str(&"\x1b[1A\x1b[2K".repeat(PROMPT.len()));
        s.extend((self.said + 1..=self.said + lines).map(|n| format!("said {n}\r\n")));
        self.said += lines;
        self.print(&(s + &PROMPT.join("\r\n") + "\r\n"));
    }

    /// Time passes: a size the session takes reaches the agent, which draws its prompt again.
    fn settle(&mut self) {
        for _ in 0..12 {
            self.h.tick(50);
            let size = self.h.holder_sent().iter().rev().find_map(|o| match o {
                Out::Control(c) => match **c {
                    Control::Resize { cols, rows, .. } => Some((cols, rows)),
                    _ => None,
                },
                _ => None,
            });
            if self.chatty {
                self.say(1);
            }
            if let Some((cols, rows)) = size {
                self.truth.resize(cols as usize, rows as usize);
                self.h.holder_control(&Control::Resized(Resized { offset: self.offset, cols, rows }));
                self.say(0);
            }
        }
        self.h.tick(1500);
        self.see();
    }

    fn see(&mut self) {
        for (conn, _, term) in &mut self.terms {
            seen(&mut self.h, *conn, term);
        }
    }

    fn rows_of(bar: Bar, rows: u32) -> u32 {
        rows - u32::from(bar == Bar::Below)
    }

    fn attach(&mut self, bar: Bar, cols: u32, rows: u32) {
        self.done.push(format!("attach {bar:?} {cols}x{rows}"));
        let conn = self.h.conn();
        let flags = Flags {
            bar: (bar == Bar::Below).then_some(true),
            over: (bar == Bar::Over).then_some(true),
            ..Flags::default()
        };
        let rows_of = Self::rows_of(bar, rows);
        let role = "attach".into();
        let hello =
            Hello { proto: CTL_PROTO, role, cols, rows: rows_of, cursor_row: rows, pid: 1, flags, ..Hello::default() };
        self.h.say(conn, &Control::Hello(hello));
        self.terms.push((conn, bar, nmux_term::Terminal::new(cols as usize, rows as usize, 5000)));
    }

    fn resize(&mut self, i: usize, cols: u32, rows: u32) {
        self.see(); // what it was sent before
        let (conn, bar, term) = &mut self.terms[i];
        self.done.push(format!("resize {i} {bar:?} {cols}x{rows}"));
        term.resize(cols as usize, rows as usize);
        let (conn, bar) = (*conn, *bar);
        let over = (bar == Bar::Over).then_some(true);
        let msg = Control::Resize { cols, rows: Self::rows_of(bar, rows), bar: Some(bar == Bar::Below), over };
        self.h.say(conn, &msg);
    }

    fn leave(&mut self, i: usize) {
        self.done.push(format!("leave {i}"));
        let (conn, ..) = self.terms.remove(i);
        self.h.say(conn, &Control::Detach { received: None, drain: None });
        self.h.sent(conn);
    }

    /// What is wrong with what the terminals show, if anything.
    fn wrong(&self) -> Option<String> {
        if self.full {
            return None; // it draws itself again after a change of size
        }
        let truth: Vec<String> = screen_lines(&self.truth).iter().map(|l| l.trim_end().to_owned()).collect();
        let at = self.truth.normal().cursor_y();
        for (i, (_, bar, term)) in self.terms.iter().enumerate() {
            let mut shown: Vec<String> = screen_lines(term).iter().map(|l| l.trim_end().to_owned()).collect();
            let barred = *bar != Bar::None;
            if barred && !shown.last().is_some_and(|l| l.contains("nmux")) {
                return Some(format!("{i} {bar:?} has no bar: {shown:#?}"));
            }
            if *bar == Bar::Below {
                shown.pop();
            } else if barred {
                shown.pop();
                shown.push(String::new()); // the row the agent leaves empty
            }
            if barred {
                let above = shown.len() - truth.len();
                if shown[above..] != truth[..] {
                    return Some(format!("{i} {bar:?} shows {shown:#?}\nand the session is {truth:#?}"));
                }
                if term.normal().cursor_y() != above + at {
                    let y = term.normal().cursor_y();
                    return Some(format!("{i} {bar:?} has its cursor on row {y} and not {}", above + at));
                }
            } else {
                // nothing but the program's output moves its cursor: it may be on any row, with the same above it
                let up = |rows: &[String], y: usize| rows[..=y].iter().rev().cloned().collect::<Vec<_>>();
                let (here, there) = (up(&shown, term.normal().cursor_y()), up(&truth, at));
                let all = all_lines(term);
                // a join leaves blank rows above a session smaller than its terminal, and what came before in the scrollback
                let gone = |a: &String, b: &String| a != b && !(a.is_empty() && all.iter().any(|l| l.trim_end() == b));
                if here.iter().zip(&there).any(|(a, b)| gone(a, b)) {
                    return Some(format!("{i} {bar:?} shows {shown:#?}\nand the session is {truth:#?}"));
                }
            }
            let all = all_lines(term);
            let count = |what: &str| all.iter().filter(|l| l.contains(what)).count();
            if count("prompt") != 1 || count("nmux") != usize::from(barred) {
                return Some(format!(
                    "{i} {bar:?} has more than one prompt or bar, or some of its scrollback: {all:#?}"
                ));
            }
        }
        None
    }

    fn check(&self) -> Result<(), String> {
        self.wrong().map_or(Ok(()), |w| Err(format!("after {:?}:\n{w}", self.done)))
    }
}

#[test]
fn a_session_that_grows_to_its_terminal_is_where_the_terminal_shows_it_and_its_prompt_is_drawn_once() {
    for bar in [Bar::None, Bar::Below, Bar::Over] {
        let mut w = World::new(20);
        w.attach(bar, 60, 29);
        w.settle();
        w.say(3);
        w.see();
        w.check().unwrap();
    }
}

/// What the agent said that is neither on a terminal's screen nor in its scrollback, between what is.
fn lost(term: &nmux_term::Terminal) -> Vec<usize> {
    let lines = all_lines(term);
    let said: Vec<usize> = lines.iter().filter_map(|l| l.trim().strip_prefix("said ")?.parse().ok()).collect();
    said.windows(2).flat_map(|w| w[0] + 1..w[1].max(w[0] + 1)).collect()
}

#[test]
fn a_terminal_that_gets_shorter_or_taller_loses_no_line_of_what_was_said() {
    // as a window dragged, a row or two at a time
    for sizes in [[28, 27, 25, 24, 19], [14, 16, 17, 21, 28]] {
        for bar in [Bar::None, Bar::Below, Bar::Over] {
            for chatty in [false, true] {
                let mut w = World::new(20);
                w.chatty = chatty;
                w.attach(bar, 60, sizes[0]);
                w.settle();
                w.say(30);
                for rows in &sizes[1..] {
                    w.resize(0, 60, *rows);
                    w.h.tick(5);
                    if chatty {
                        w.say(2);
                    }
                }
                w.settle();
                w.say(3);
                w.see();
                w.check().unwrap();
                assert_eq!(lost(&w.terms[0].2), [] as [usize; 0], "{bar:?} {chatty} {sizes:?}");
            }
        }
    }
}

#[test]
fn a_size_changed_under_a_full_screen_program_is_put_right_as_it_leaves_with_nothing_more_said() {
    for bar in [Bar::Below, Bar::Over] {
        let mut w = World::new(20);
        w.attach(bar, 60, 20);
        w.settle();
        w.say(30);
        w.full = true;
        w.print("\x1b[?1049h\x1b[H\x1b[2Jan editor");
        w.resize(0, 60, 15);
        w.settle();
        w.print("\x1b[?1049l");
        w.full = false;
        w.h.tick(100);
        w.see();
        w.check().unwrap();
    }
}

/// One life of a session, drawn at random: terminals with this bar attach, change size and leave, while the agent says things
/// and full-screen programs come and go over it.
fn lived(bar: Bar, seed: u64) -> Result<(), String> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut r = |n: u32| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        u32::try_from((x >> 20) % u64::from(n)).unwrap()
    };
    let mut w = World::new(20);
    w.chatty = seed % 2 == 0;
    for step in 0..10 {
        let (cols, rows) = (50 + 10 * r(3), 12 + r(20));
        let which = r(u32::try_from(w.terms.len().max(1)).unwrap()) as usize;
        match if step == 0 { 0 } else { r(6) } {
            0 if w.terms.len() < 3 => w.attach(bar, cols, rows),
            1 | 2 if !w.terms.is_empty() => w.resize(which, cols, rows),
            3 if w.terms.len() > 1 => w.leave(which),
            4 => {
                w.done.push("full screen".into());
                w.full = !w.full;
                w.print(if w.full { "\x1b[?1049h\x1b[H\x1b[2Jan editor" } else { "\x1b[?1049l" });
            }
            _ => {
                let n = [1, 3, 30][r(3) as usize];
                w.done.push(format!("say {n}"));
                w.say(n);
            }
        }
        w.settle();
        w.say(1);
        w.see();
        w.check()?;
    }
    // a terminal resized with the bar below the session can still lose a line when it is shared, though far fewer than it did
    match w.terms.iter().map(|(_, _, term)| lost(term)).find(|l| !l.is_empty()) {
        Some(lines) if bar != Bar::Below => Err(format!("after {:?}:\nthe scrollback lacks {lines:?}", w.done)),
        _ => Ok(()),
    }
}

#[test]
fn every_terminal_shows_the_session_however_they_come_and_go_and_change_size() {
    // more with NMUX_LIVES
    let lives = std::env::var("NMUX_LIVES").ok().and_then(|n| n.parse().ok()).unwrap_or(60);
    let mut wrong: Vec<(Bar, u64, String)> = Vec::new();
    for bar in [Bar::None, Bar::Below, Bar::Over] {
        wrong.extend((1..=lives).filter_map(|seed| lived(bar, seed).err().map(|e| (bar, seed, e))));
    }
    let shortest = wrong.iter().min_by_key(|(_, _, e)| e.len());
    let count = |bar: Bar| wrong.iter().filter(|w| w.0 == bar).count();
    assert!(
        wrong.is_empty(),
        "of {lives} each, {} with no bar, {} below, {} over; {}",
        count(Bar::None),
        count(Bar::Below),
        count(Bar::Over),
        shortest.map(|(b, s, e)| format!("{b:?} {s}: {e}")).unwrap_or_default()
    );
}

/// The colours of row `y`'s first cells, with the flags kept with them.
fn pens(term: &nmux_term::Terminal, y: usize, n: usize) -> Vec<(u32, u32)> {
    let mut line = nmux_term::LineBuf::new();
    let b = term.normal();
    assert!(b.read_line(b.base_y() + y, &mut line));
    (0..n).map(|x| line.cell(x).attr).map(|a| (a.fg, a.bg)).collect()
}

#[test]
fn what_is_printed_in_a_colour_set_before_is_in_it_with_a_bar_to_take_off_first() {
    for bar in [Bar::None, Bar::Below, Bar::Over] {
        let mut w = World::new(20);
        w.attach(bar, 60, 20);
        w.settle();
        w.print("\x1b[1;1H\x1b[31;1mred");
        w.h.tick(100);
        w.print(" red still\x1b[0m\x1b[32m green");
        w.see();
        assert_eq!(pens(&w.terms[0].2, 0, 18), pens(&w.truth, 0, 18), "{bar:?}");
    }
}

/// What a server had on its screen and wrote down as it went, the output so far being `out`.
fn leaves(out: &str) -> Value {
    let mut h = H::new(&json!({ "stateFile": "/nowhere" }), false);
    h.start(&hello(1, (0, 0)));
    h.data(0, out);
    h.event(Event::Term);
    h.tick(10_000);
    let mut written =
        h.effects().into_iter().filter_map(|e| if let Effect::WriteState(doc) = e { Some(doc) } else { None });
    Value::Object(written.next_back().unwrap())
}

/// The screen as a request is answered, without the blank rows at its end.
fn screen_of(h: &mut H) -> String {
    let conn = h.conn();
    let text = h.captured(conn);
    text.trim_end().to_owned()
}

impl H {
    fn captured(&mut self, conn: ConnId) -> String {
        self.say(
            conn,
            &serde_json::from_value(json!({ "t": "HELLO", "proto": CTL_PROTO, "role": "control" })).unwrap(),
        );
        self.say(conn, &serde_json::from_value(json!({ "t": "REQ", "id": 1, "op": "SCREEN", "args": {} })).unwrap());
        text(&self.sent(conn))
    }

    /// A server that takes the session over from the one that left `record`, with a ring from `start` on.
    fn takes_over(record: Value, out: &str, start: usize, spec: &Value) -> Self {
        let mut h = Self::after(spec, true, Some(record));
        h.start(&hello(1, (start as u64, out.len() as u64)));
        h.data(start as u64, &out[start..]);
        h.effects();
        h
    }
}

/// A program that sets what it needs and draws its page once, and then only what changes in it.
fn page_and_changes() -> (String, usize) {
    let mut out = "\x1b[?2004h\x1b[>7u".to_owned();
    for y in 1..=20 {
        let _ = write!(out, "\x1b[{y};1H\x1b[39;49mrow {y}");
    }
    let drawn = out.len();
    for n in 0..200 {
        let _ = write!(out, "\x1b[22;1H\x1b[38;5;95m\x1b[49mtick {n}\x1b[39;49m");
    }
    (out, drawn)
}

#[test]
fn a_server_after_one_that_left_its_screen_has_all_of_it_though_the_ring_does_not() {
    let (out, drawn) = page_and_changes();
    let record = leaves(&out);
    let torn = drawn + out[drawn..].find("[39;49m").unwrap() + 3; // the ring begins inside a sequence
    let mut h = H::takes_over(record.clone(), &out, torn, &json!({}));
    let screen = screen_of(&mut h);
    assert!(screen.starts_with("row 1\n") && screen.contains("row 20\n\ntick 199"), "{screen}");
    assert!(!screen.contains("49m"), "{screen}");
    // what the program had set is told a terminal that attaches
    let conn = h.attach(80, 24, None, None);
    h.tick(1000);
    let join = text(&h.sent(conn));
    assert!(join.contains("\x1b[?2004h") && join.contains("\x1b[>7u"), "{join:?}");

    // the output that came after that server had gone is drawn over what it left
    let more = format!("{out}\x1b[1;1Hnew row\x1b[22;1Hlast tick");
    let screen = screen_of(&mut H::takes_over(record, &more, torn, &json!({})));
    assert!(screen.starts_with("new row\nrow 2\n") && screen.ends_with("last tick"), "{screen}");
}

#[test]
fn a_screen_is_left_as_of_the_last_whole_sequence_with_the_alternate_one_and_what_is_under_it() {
    let (out, drawn) = page_and_changes();
    let half = format!("{out}\x1b[2;1");
    let record = leaves(&half);
    let screen = screen_of(&mut H::takes_over(record, &format!("{half}Hmoved"), drawn + 7, &json!({})));
    assert!(screen.starts_with("row 1\nmoved\nrow 3\n"), "{screen}");

    let over = format!("{out}\x1b[?1049h\x1b[H\x1b[2Ja pager");
    let mut h = H::takes_over(leaves(&over), &format!("{over} on top"), drawn + 7, &json!({}));
    assert_eq!(screen_of(&mut h), "a pager on top");
    let back = format!("{over} on top");
    h.data(back.len() as u64, "\x1b[?1049l");
    assert!(screen_of(&mut h).starts_with("row 1\nrow 2\n"), "the program's own screen is there again");
}

#[test]
fn with_no_screen_left_the_modes_are_known_and_the_program_is_given_another_size_for_a_moment() {
    let (out, drawn) = page_and_changes();
    let resizes = |h: &mut H| -> Vec<(u32, u32)> {
        let sent = h.holder_sent();
        controls(&sent)
            .into_iter()
            .filter_map(|c| if let Control::Resize { cols, rows, .. } = c { Some((*cols, *rows)) } else { None })
            .collect()
    };
    let knows = json!({ "recover": { "modes": "\u{1b}[?2004h", "nudge": true } });
    // one from before there was any of this left nothing
    let mut h = H::takes_over(json!({}), &out, drawn + 7, &knows);
    assert!(!screen_of(&mut h).contains("49m"), "the rest of a sequence is not shown");
    assert_eq!(resizes(&mut h), [(79, 24)]);
    h.tick(500);
    assert_eq!(resizes(&mut h), [(80, 24)], "and has its own again");
    let conn = h.attach(80, 24, None, None);
    h.tick(1000);
    assert!(text(&h.sent(conn)).contains("\x1b[?2004h"));

    // a server that crashed left the modes
    let mut crashed = leaves(&out);
    crashed["left"]["screen"] = Value::Null;
    let mut h = H::takes_over(crashed, &out, drawn + 7, &json!({}));
    assert_eq!(resizes(&mut h), [], "nobody said that this program would draw its screen again");
    let conn = h.attach(80, 24, None, None);
    h.tick(1000);
    let join = text(&h.sent(conn));
    assert!(join.contains("\x1b[?2004h") && join.contains("\x1b[>7u"), "{join:?}");

    // a ring that has all of the output is all there is to it
    let mut h = H::takes_over(leaves(&out), &out, 0, &knows);
    assert!(screen_of(&mut h).starts_with("row 1\n"));
    assert_eq!(resizes(&mut h), []);
}
