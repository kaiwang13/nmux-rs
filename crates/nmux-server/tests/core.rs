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

// ---- the picture behind the screen and the day lines: test/unit/ambient.test.js -------------------------------------

const QUIET_MS: u64 = 1500;

/// A session named `api` on a 60 by 20 pty, at 23:59:30 UTC on 1 November 2026, with its output in a terminal too.
fn ambient(overlay: &Value) -> (H, nmux_term::Terminal) {
    // no pings: here nothing writes them out as they come, and a terminal with something queued is not drawn into
    let quiet = json!({ "name": "api", "pty": { "cols": 60, "rows": 20 }, "timers": { "holderPingMs": 10_000_000 },
        "config": { "overlay": overlay, "clients": { "pingMs": 10_000_000 } } });
    let mut h = H::new(&quiet, false);
    h.now = Now { time: Time::from_ms(1000), wall_ms: 1_793_577_570_000 };
    let mut hello60 = hello(1, (0, 0));
    hello60.pty = Size { cols: 60, rows: 20 };
    hello60.resize_log = vec![Resized { offset: 0, cols: 60, rows: 20 }];
    h.start(&hello60);
    (h, nmux_term::Terminal::new(60, 20, 1000))
}

/// A terminal that asked for what is drawn behind the screen, and knows its colours.
fn painting(h: &mut H, cols: u32, paint: bool, view: bool) -> ConnId {
    let conn = h.conn();
    let hello = Hello {
        proto: CTL_PROTO,
        role: "attach".into(),
        cols,
        rows: 20,
        cursor_row: 20,
        pid: 1,
        colors: Some(nmux_wire::Colors {
            fg: Some("rgb:cccc/cccc/cccc".into()),
            bg: Some("rgb:1e1e/1e1e/1e1e".into()),
        }),
        flags: Flags { paint: paint.then_some(true), view: view.then_some(true), ..Flags::default() },
        ..Hello::default()
    };
    h.say(conn, &Control::Hello(hello));
    h.tick(0);
    conn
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

fn paints(outs: &[Out]) -> Vec<(String, String)> {
    controls(outs)
        .into_iter()
        .filter_map(
            |c| if let Control::Paint { bytes, undo, .. } = c { Some((bytes.clone(), undo.clone())) } else { None },
        )
        .collect()
}

fn screen_lines(term: &nmux_term::Terminal) -> Vec<String> {
    let b = term.normal();
    (b.base_y()..b.len()).map(|y| b.line_text(y, true, 0, None).unwrap_or_default()).collect()
}

#[test]
fn nothing_is_drawn_while_the_session_prints_then_the_picture_goes_where_cells_are_empty() {
    let (mut h, mut term) = ambient(&json!({ "watermark": true, "timeZone": "UTC" }));
    let c = painting(&mut h, 60, true, false);
    h.data(0, "$ ");
    seen(&mut h, c, &mut term);
    h.tick(1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)), [], "it has only just printed");
    h.tick(QUIET_MS);
    let got = paints(&seen(&mut h, c, &mut term));
    assert_eq!(got.len(), 1);
    assert!(got[0].0.contains("\x1b[0;48;2;46;46;46m"));
    assert!(
        got[0].0.chars().all(|ch| ch == '\x1b' || "[0123456789;?HXlhmAB G".contains(ch)),
        "only erasing and moving: no text"
    );
    h.tick(1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)), [], "the same picture is not sent again");
}

#[test]
fn text_stays_in_front_and_a_cell_with_anything_in_it_is_never_painted() {
    let (mut h, mut term) = ambient(&json!({ "watermark": true, "timeZone": "UTC" }));
    let c = painting(&mut h, 60, true, false);
    let full = (0..17).map(|_| "x".repeat(60)).collect::<Vec<_>>().join("\r\n");
    h.data(0, &format!("$ \r\n{full}\x1b[1;3H"));
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)), [], "there is nowhere to put it");
}

#[test]
fn a_new_day_starts_with_a_line_above_a_screen_that_is_otherwise_as_it_was() {
    let (mut h, mut term) = ambient(&json!({ "watermark": true, "dayLines": true, "timeZone": "UTC" }));
    let c = painting(&mut h, 60, true, false);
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
fn a_terminal_that_changed_size_is_written_over_once_things_are_quiet() {
    let (mut h, mut term) = ambient(&json!({ "watermark": true, "timeZone": "UTC" }));
    let c = painting(&mut h, 60, true, false);
    h.data(0, "$ ");
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)).len(), 1);
    h.say(c, &Control::Redraw);
    h.tick(1000);
    let got = seen(&mut h, c, &mut term);
    assert!(paints(&got).is_empty() && !text(&got).is_empty(), "written over first");
    h.tick(1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)).len(), 1, "then drawn again");
}

#[test]
fn a_client_that_did_not_ask_or_is_not_the_sessions_size_gets_nothing() {
    for (cols, paint, view) in [(60, false, false), (61, true, true)] {
        let (mut h, mut term) = ambient(&json!({ "watermark": true, "dayLines": true, "timeZone": "UTC" }));
        let c = painting(&mut h, cols, paint, view);
        h.data(0, "$ ");
        seen(&mut h, c, &mut term);
        h.tick(QUIET_MS + 1000);
        assert_eq!(paints(&seen(&mut h, c, &mut term)), [], "cols {cols}, paint {paint}");
    }
}

#[test]
fn on_a_fixed_emulator_the_picture_is_laid_out_on_the_terminal_and_takes_back_whole() {
    let mut h = H::new(
        &json!({ "name": "api", "pty": { "cols": 60, "rows": 20 },
            "config": { "stream": { "repaint": true }, "overlay": { "watermark": true, "timeZone": "UTC" } } }),
        false,
    );
    let mut hello60 = hello(1, (0, 0));
    hello60.pty = Size { cols: 60, rows: 20 };
    hello60.resize_log = vec![Resized { offset: 0, cols: 60, rows: 20 }];
    h.start(&hello60);
    let c = painting(&mut h, 60, true, false);
    let mut term = nmux_term::Terminal::new(60, 20, 1000);
    let rows: Vec<String> = std::iter::once(format!("╭{}╮", "─".repeat(58)))
        .chain((0..17).map(|i| format!("│{:<58}│", format!(" line {i}"))))
        .chain(std::iter::once(format!("╰{}╯", "─".repeat(58))))
        .collect();
    h.data(0, &(rows.join("\r\n") + "\r\n"));
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 1000);
    let got = paints(&seen(&mut h, c, &mut term));
    let (bytes, undo) = got.first().cloned().expect("there is room for it inside the box");
    let cols: Vec<usize> = bytes
        .split("\x1b[")
        .filter_map(|p| p.split_once('H').map(|(pos, _)| pos))
        .filter_map(|pos| pos.split_once(';').and_then(|(_, c)| c.parse().ok()))
        .collect();
    assert!(cols.iter().all(|c| *c < 60), "every run starts inside 60 columns: {cols:?}");
    let before = screen_lines(&term);
    term.write(bytes.as_bytes());
    term.write(undo.as_bytes());
    assert_eq!(screen_lines(&term), before, "the box is whole");
}

#[test]
fn a_time_zone_the_c_library_takes_and_intl_does_not_is_no_reason_to_stop() {
    let (mut h, mut term) = ambient(&json!({ "watermark": true, "dayLines": true, "timeZone": ":/etc/localtime" }));
    let c = painting(&mut h, 60, true, false);
    h.data(0, "$ ");
    seen(&mut h, c, &mut term);
    h.tick(QUIET_MS + 1000);
    assert_eq!(paints(&seen(&mut h, c, &mut term)).len(), 1);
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
    h.say(c, &Control::Resize { cols: 30, rows: 10 });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.say(c, &Control::Resync { alt: None, skipped: None });
    h.holder_control(&Control::Gap { from: 70, to: 170 });
    h.tick(100);
    assert_eq!(phase(&mut h, k), "PAUSED");
    assert!(!controls(&h.sent(c)).iter().any(|m| matches!(m, Control::SnapshotBegin { .. })), "nothing was joined");
    h.say(c, &Control::Resize { cols: 80, rows: 24 });
    read_until(&mut h, c, |_, got| controls(got).iter().any(|m| matches!(m, Control::SnapshotEnd)));
    assert_eq!(phase(&mut h, k), "LIVE", "growing back joins it again");
}

#[test]
fn what_passes_while_a_client_is_paused_in_a_join_is_made_up_for_when_it_grows_back() {
    let mut h = floored(16);
    let c = h.attach(80, 24, None, None);
    let k = h.control();
    assert_eq!(phase(&mut h, k), "JOINING", "held open: its terminal has not read the first piece");
    h.say(c, &Control::Resize { cols: 30, rows: 10 });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.data(70, "during-2\r\n");
    h.say(c, &Control::Resize { cols: 80, rows: 24 });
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
    h.say(c, &Control::Resize { cols: 30, rows: 10 });
    assert_eq!(phase(&mut h, k), "PAUSED");
    h.holder_sent();
    h.say(c, &Control::Resize { cols: 70, rows: 20 });
    assert_eq!(phase(&mut h, k), "JOINING");
    h.tick(100);
    let sent = h.holder_sent();
    assert!(
        controls(&sent).iter().any(|m| matches!(m, Control::Resize { cols: 70, rows: 20 })),
        "the pty follows: {sent:?}"
    );
}
