//! The server's core driven as the run loop drives it, with a holder and clients that are only frames: what
//! `test/unit/resume.test.js` and `test/unit/remote.test.js` check of the Node session, and the flows they go through.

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
    // no pings: here nothing writes them out as they come, and a terminal with something queued is not drawn into
    let quiet = json!({ "name": "api", "pty": { "cols": 60, "rows": 20 }, "timers": { "holderPingMs": 10_000_000 },
        "config": { "overlay": overlay, "stream": stream, "clients": { "pingMs": 10_000_000 } } });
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
        flags: Flags { bar: bar.then_some(true), truecolor: Some(true), ..Flags::default() },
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
    h.say(a, &Control::Resize { cols: 60, rows: 24, bar: Some(true), over: None }); // a taller terminal, still above the session
    h.tick(300);
    let got = text(&seen(&mut h, a, &mut aterm));
    assert!(got.contains("\x1b[25;1H") && got.contains("nmux"), "the bar on its new last row: {got:?}");
    assert!(!got.contains("\x1b[2K$ "), "and a screen not its size is not written over: {got:?}");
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
        flags: Flags { over: Some(true), truecolor: Some(true), ..Flags::default() },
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
