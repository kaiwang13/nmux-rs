//! The holder's logic, driven as its run loop drives it, on a clock that is a value: what `server.js`, `child.js` and
//! `main.js` do, timer for timer. In the Node code most of this could only be reached through a real holder
//! (`test/integration/flow.test.js`, which is also run against the binary in `crates/nmux/tests`).

use nmux_holder::{ConnId, Effect, Event, Holder, HolderSpec, Started};
use nmux_io::{Now, Time};
use nmux_platform::{Lflags, Signal};
use nmux_wire::{Colors, Control, Frame, FrameDecoder, Write, decode_data, encode_write};
use serde_json::{Value, json};

const UID: u32 = 1000;
const CHILD: i32 = 4242;
const ME: i32 = 4241;

fn spec(ring_bytes: usize, timers: &Value) -> HolderSpec {
    let v = json!({ "schema": "nmux.holderspec/1", "id": "abcd1", "argv": ["/bin/sh"], "env": {}, "cwd": "/", "cols": 80,
        "rows": 24, "ringBytes": ring_bytes, "sessiondCmd": ["srv", "--recover"], "gen": 3, "runtimeDir": "/tmp/x",
        "timers": timers });
    HolderSpec::parse(v.to_string().as_bytes()).unwrap()
}

/// What the holder sent on a connection.
#[derive(Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // a test's record
enum Sent {
    C(Control),
    Data(u64, Vec<u8>),
}

/// The holder, as its run loop sees it.
struct H {
    core: Holder,
    now: Now,
    effects: Vec<Effect>,
    next_conn: u64,
}

impl H {
    fn new(ring_bytes: usize, timers: &Value) -> Self {
        let me = Started {
            pid: ME,
            proc_start: Some("100".into()),
            uid: UID,
            child_pid: CHILD,
            child_start: Some("101".into()),
            pts_name: "/dev/pts/9".into(),
            leader_error: None,
        };
        let core = Holder::new(&spec(ring_bytes, timers), me).unwrap();
        let mut h = Self {
            core,
            now: Now { time: Time::from_ms(1_000_000), wall_ms: 1_793_570_400_000 },
            effects: Vec::new(),
            next_conn: 0,
        };
        h.ev(Event::Started);
        h
    }

    fn plain() -> Self {
        Self::new(1 << 20, &json!({}))
    }

    fn ev(&mut self, event: Event<'_>) {
        self.core.on_event(event, self.now);
        while let Some(e) = self.core.next_effect() {
            self.effects.push(e);
        }
    }

    fn take(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The events of the log records among the effects, which are taken.
    fn logs(&mut self) -> Vec<&'static str> {
        self.take().into_iter().filter_map(|e| if let Effect::Log(l) = e { Some(l.ev) } else { None }).collect()
    }

    /// The effects other than log records, which are taken.
    fn acts(&mut self) -> Vec<Effect> {
        self.take().into_iter().filter(|e| !matches!(e, Effect::Log(_))).collect()
    }

    /// `clock.tick(ms)`: each timer due on the way fires at its own time.
    fn tick(&mut self, ms: u64) {
        let target = self.now.time.after(ms);
        while let Some(due) = self.core.next_deadline().filter(|&d| d <= target) {
            self.now = Now { time: due, wall_ms: self.now.wall_ms + i64::try_from(due.since(self.now.time)).unwrap() };
            self.ev(Event::Tick);
        }
        self.now =
            Now { time: target, wall_ms: self.now.wall_ms + i64::try_from(target.since(self.now.time)).unwrap() };
    }

    /// Time this process lost: the clock moves on and only then do timers fire, late.
    fn jump(&mut self, ms: u64) {
        self.now = self.now.after(ms);
        self.ev(Event::Tick);
    }

    fn accept(&mut self, uid: Option<u32>) -> ConnId {
        let conn = ConnId(self.next_conn);
        self.next_conn += 1;
        self.ev(Event::Accepted { conn, peer_uid: uid });
        conn
    }

    /// A server that has connected and read its greeting.
    fn connect(&mut self) -> ConnId {
        let conn = self.accept(Some(UID));
        let hello = self.sent(conn);
        assert!(matches!(hello.first(), Some(Sent::C(Control::HHello(_)))), "{hello:?}");
        conn
    }

    fn control(&mut self, conn: ConnId, message: Control) {
        self.ev(Event::Frame { conn, frame: Frame::Control(message) });
    }

    fn attach(&mut self, conn: ConnId, from_offset: u64, flow: bool) {
        self.control(conn, Control::Attach { from_offset, pid: 77, flow });
    }

    fn write(&mut self, conn: ConnId, bytes: &[u8], watch_id: u32, lone_esc: bool) {
        let mut frame = Vec::new();
        encode_write(&mut frame, &Write { watch_id, lone_esc, bytes }).unwrap();
        self.ev(Event::Frame { conn, frame: Frame::Write(&frame[5..]) });
    }

    fn output(&mut self, bytes: &[u8]) {
        self.ev(Event::Output(bytes));
    }

    /// Everything queued on `conn`, which is then taken as written.
    fn sent(&mut self, conn: ConnId) -> Vec<Sent> {
        let Some(out) = self.core.conn_out(conn) else { return Vec::new() };
        let bytes = out.pending().to_vec();
        out.consume(bytes.len());
        let mut decoder = FrameDecoder::new();
        let mut at = 0;
        let mut sent = Vec::new();
        while let Some((frame, len)) = decoder.decode(&bytes[at..]).unwrap() {
            sent.push(match frame {
                Frame::Control(c) => Sent::C(c),
                Frame::Data(p) => {
                    let d = decode_data(p).unwrap();
                    Sent::Data(d.offset, d.bytes.to_vec())
                }
                other => panic!("{other:?}"),
            });
            at += len;
        }
        sent
    }

    /// Only the control messages sent on `conn`.
    fn controls(&mut self, conn: ConnId) -> Vec<Control> {
        self.sent(conn).into_iter().filter_map(|s| if let Sent::C(c) = s { Some(c) } else { None }).collect()
    }

    /// What the pty has been given, which is then taken as written.
    fn pty(&mut self) -> Vec<u8> {
        let out = self.core.pty_out();
        let mut bytes = Vec::new();
        while let Some(front) = out.front() {
            bytes.extend_from_slice(front);
            let n = front.len();
            out.consume(n);
        }
        bytes
    }

    fn exited(&mut self, code: Option<i32>, signal: Option<i32>) {
        self.ev(Event::ChildExited { code, signal });
    }
}

fn data(sent: &[Sent]) -> Vec<u8> {
    sent.iter().flat_map(|s| if let Sent::Data(_, b) = s { b.clone() } else { Vec::new() }).collect()
}

fn exit_of(sent: &[Sent]) -> Option<&nmux_wire::Exit> {
    sent.iter().find_map(|s| if let Sent::C(Control::Exit(e)) = s { Some(e) } else { None })
}

const COOKED: Lflags = Lflags { icanon: true, isig: true, echo: true };

// ---- the greeting --------------------------------------------------------------------------------------------------------

#[test]
fn a_server_is_greeted_as_the_node_holder_greets_it_with_the_last_lflag_after() {
    let mut h = H::plain();
    assert!(h.take().contains(&Effect::ReadLflag), "the modes are read at once");
    h.ev(Event::Lflag(Some((COOKED, CHILD))));
    h.output(b"hi");
    let conn = h.accept(Some(UID));
    let sent = h.sent(conn);
    let Sent::C(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(
        serde_json::to_string(hello).unwrap(),
        concat!(
            r#"{"t":"H_HELLO","proto":1,"holderVersion":"0.2.0","gen":3,"pid":4241,"procStart":"100","#,
            r#""pty":{"cols":80,"rows":24},"ring":{"start":0,"end":2},"resizeLog":[{"offset":0,"cols":80,"rows":24}],"#,
            r#""exited":null,"ptsName":"/dev/pts/9","caps":["flow","colors"],"claude":{"pid":4242,"procStart":"101"}}"#
        )
    );
    assert_eq!(
        serde_json::to_string(match &sent[1] {
            Sent::C(c) => c,
            other @ Sent::Data(..) => panic!("{other:?}"),
        })
        .unwrap(),
        r#"{"t":"LFLAG","icanon":true,"isig":true,"echo":true,"fgIsClaude":true,"fg":4242}"#
    );
    assert_eq!(sent.len(), 2, "nothing is streamed before ATTACH");
}

#[test]
fn modes_are_read_every_250_ms_and_only_a_change_is_sent() {
    let mut h = H::plain();
    let conn = h.connect();
    h.take();
    h.ev(Event::Lflag(Some((COOKED, CHILD))));
    assert_eq!(h.controls(conn).len(), 1);
    h.tick(249);
    assert!(!h.take().contains(&Effect::ReadLflag));
    h.tick(1);
    assert!(h.take().contains(&Effect::ReadLflag));
    h.ev(Event::Lflag(Some((COOKED, CHILD))));
    assert!(h.controls(conn).is_empty(), "the same again is not sent");
    h.tick(250);
    h.ev(Event::Lflag(Some((Lflags { icanon: false, isig: false, echo: false }, 5000))));
    let sent = h.controls(conn);
    assert!(matches!(&sent[..], [Control::Lflag(l)] if !l.icanon && !l.fg_is_child && l.fg == Some(5000)), "{sent:?}");
    h.tick(250);
    h.ev(Event::Lflag(None));
    assert!(h.controls(conn).is_empty(), "a pty that cannot be read says nothing");
    h.tick(250);
    assert!(h.take().contains(&Effect::ReadLflag), "and is read again all the same");
}

#[test]
fn a_second_server_is_busy_and_another_user_is_forbidden() {
    let mut h = H::plain();
    let first = h.connect();
    let busy = h.accept(Some(UID));
    let foreign = h.accept(Some(0));
    let unknown = h.accept(None);
    let acts = h.acts();
    assert!(acts.contains(&Effect::Refuse { conn: busy, code: "BUSY" }));
    assert!(acts.contains(&Effect::Refuse { conn: foreign, code: "FORBIDDEN" }));
    assert!(acts.contains(&Effect::Refuse { conn: unknown, code: "FORBIDDEN" }));
    assert!(h.core.conn_out(busy).is_none());
    h.ev(Event::ConnClosed(busy));
    assert!(h.core.conn_out(first).is_some(), "a refused connection that goes takes nothing with it");
}

// ---- output ---------------------------------------------------------------------------------------------------------------

#[test]
fn output_is_kept_until_attach_and_what_the_ring_lost_is_a_gap() {
    let mut h = H::new(16, &json!({}));
    h.output(b"0123456789abcdefXYZ");
    let conn = h.connect();
    h.attach(conn, 0, true);
    let sent = h.sent(conn);
    assert_eq!(sent[0], Sent::C(Control::Gap { from: 0, to: 3 }));
    assert_eq!(data(&sent), b"3456789abcdefXYZ");
    assert!(matches!(sent[1], Sent::Data(3, _)), "from where the ring starts");
    h.output(b"!");
    assert_eq!(h.sent(conn), [Sent::Data(19, b"!".to_vec())]);
}

#[test]
fn a_server_that_comes_back_gets_what_it_had_not_seen() {
    let mut h = H::plain();
    h.output(b"abcdef");
    let conn = h.connect();
    h.attach(conn, 4, true);
    assert_eq!(h.sent(conn), [Sent::Data(4, b"ef".to_vec())]);
    assert!(h.acts().contains(&Effect::IdentifyServer { pid: 77 }));
}

// ---- flow control ------------------------------------------------------------------------------------------------------

fn flow(h: &mut H) -> Vec<Effect> {
    h.acts().into_iter().filter(|e| matches!(e, Effect::PauseOutput | Effect::ResumeOutput)).collect()
}

#[test]
fn a_server_that_does_not_acknowledge_pauses_the_child_at_the_limit_and_only_until_it_does() {
    let mut h = H::new(1 << 20, &json!({ "flowHighBytes": 65536, "drainAfterMs": 600_000 }));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(&vec![b'x'; 60000]);
    assert_eq!(flow(&mut h), []);
    h.output(&vec![b'x'; 10000]);
    assert_eq!(flow(&mut h), [Effect::PauseOutput]);
    h.control(conn, Control::Ack { offset: 30000 });
    assert_eq!(flow(&mut h), [], "40000 unparsed is above the low mark");
    h.tick(10_000);
    assert_eq!(flow(&mut h), [], "nothing goes on by itself");
    h.control(conn, Control::Ack { offset: 40000 });
    assert_eq!(flow(&mut h), [Effect::ResumeOutput]);
    assert_eq!(data(&h.sent(conn)).len(), 70000, "nothing was lost");
}

#[test]
fn the_limit_holds_before_any_server_has_come_and_is_half_a_small_ring_at_most() {
    let mut h = H::new(64, &json!({ "flowHighBytes": 2_097_152, "drainAfterMs": 600_000 }));
    h.output(&[b'x'; 31]);
    assert_eq!(flow(&mut h), []);
    h.output(&[b'x'; 1]);
    assert_eq!(flow(&mut h), [Effect::PauseOutput]);
}

#[test]
fn a_server_that_goes_quiet_can_never_hang_the_child() {
    let mut h = H::new(1 << 20, &json!({ "flowHighBytes": 65536, "drainAfterMs": 300 }));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(&vec![b'x'; 70000]);
    assert_eq!(flow(&mut h), [Effect::PauseOutput]);
    h.tick(299);
    assert_eq!(flow(&mut h), []);
    h.tick(41);
    let mut acts = h.take();
    assert!(
        acts.iter()
            .any(|e| matches!(e, Effect::Log(l) if l.ev == "flow.server_quiet" && l.fields["unparsed"] == 70000))
    );
    acts.retain(|e| matches!(e, Effect::ResumeOutput));
    assert_eq!(acts, [Effect::ResumeOutput]);
    h.output(&vec![b'x'; 200_000]);
    assert_eq!(flow(&mut h), [], "drained around until it acknowledges something");
    h.control(conn, Control::Ack { offset: 1 });
    assert_eq!(flow(&mut h), [Effect::PauseOutput]);
}

#[test]
fn an_older_server_that_never_asked_for_flow_control_gets_none() {
    let mut h = H::new(1 << 20, &json!({ "flowHighBytes": 65536, "drainAfterMs": 600_000 }));
    h.output(&vec![b'x'; 70000]);
    assert_eq!(flow(&mut h), [Effect::PauseOutput], "paused while nobody is there");
    let conn = h.connect();
    h.attach(conn, 0, false);
    assert_eq!(flow(&mut h), [Effect::ResumeOutput]);
    h.output(&vec![b'x'; 300_000]);
    assert_eq!(flow(&mut h), []);
}

#[test]
fn a_paused_holder_looks_for_the_child_having_gone_and_reads_what_it_left() {
    let mut h = H::new(1 << 20, &json!({ "flowHighBytes": 65536, "drainAfterMs": 600_000 }));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(&vec![b'x'; 70000]);
    assert_eq!(flow(&mut h), [Effect::PauseOutput]);
    h.exited(Some(0), None);
    h.tick(40);
    assert_eq!(flow(&mut h), [Effect::ResumeOutput]);
}

// ---- the child's exit -------------------------------------------------------------------------------------------------

#[test]
fn the_exit_waits_for_the_pty_to_close_and_never_overtakes_the_output() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(b"bye");
    h.exited(Some(7), None);
    assert!(exit_of(&h.sent(conn)).is_none(), "the pty is still open");
    h.output(b" for now");
    h.ev(Event::PtyClosed);
    let sent = h.sent(conn);
    assert_eq!(data(&sent), b" for now");
    assert!(matches!(sent.last(), Some(Sent::C(Control::Exit(_)))), "{sent:?}");
    let exit = exit_of(&sent).unwrap();
    assert_eq!(
        serde_json::to_string(&Control::Exit(exit.clone())).unwrap(),
        r#"{"t":"EXIT","code":7,"signal":null,"at":"2026-11-01T22:00:00.000Z","shuttingDown":false,"detectedBy":"pty"}"#
    );
    assert!(h.core.child_exited());
}

#[test]
fn a_pty_held_open_by_something_left_behind_is_read_and_closed_after_200_ms() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.exited(None, Some(1));
    h.tick(199);
    assert!(!h.acts().iter().any(|e| matches!(e, Effect::ReadTail { .. })));
    h.tick(1);
    assert!(h.acts().contains(&Effect::ReadTail { read: true, then_close: true }));
    h.output(b"tail");
    h.ev(Event::PtyClosed);
    let sent = h.sent(conn);
    assert_eq!(data(&sent), b"tail");
    let exit = exit_of(&sent).unwrap();
    assert_eq!((exit.code, exit.signal.as_deref(), exit.detected_by.as_str()), (Some(0), Some("SIGHUP"), "pty"));
}

#[test]
fn a_pty_that_closed_first_has_the_exit_reported_as_soon_as_the_child_is_collected() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.ev(Event::PtyClosed);
    assert!(exit_of(&h.sent(conn)).is_none());
    h.exited(Some(3), None);
    assert_eq!(exit_of(&h.sent(conn)).and_then(|e| e.code), Some(3));
}

#[test]
fn a_child_found_gone_by_looking_is_reported_by_proc_once_the_tail_is_read() {
    let mut h = H::new(1 << 20, &json!({ "procPollMs": 10, "exitGraceMs": 10 }));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.exited(Some(0), None);
    h.tick(30);
    assert!(h.acts().contains(&Effect::ReadTail { read: true, then_close: false }));
    h.output(b"last");
    h.ev(Event::TailRead);
    let sent = h.sent(conn);
    assert_eq!(data(&sent), b"last");
    let exit = exit_of(&sent).unwrap();
    assert_eq!((exit.code, exit.signal.as_deref(), exit.detected_by.as_str()), (None, None, "proc"));
    h.ev(Event::PtyClosed);
    assert!(exit_of(&h.sent(conn)).is_none(), "one exit");
}

#[test]
fn the_exit_waits_for_output_held_back_by_a_full_connection() {
    let mut h = H::new(8 << 20, &json!({}));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(&vec![b'x'; 5 << 20]);
    h.ev(Event::PtyClosed);
    h.exited(Some(0), None);
    let first = h.sent(conn);
    assert!(exit_of(&first).is_none(), "4 MiB and more are queued: the rest waits");
    h.ev(Event::Drained(conn));
    let rest = h.sent(conn);
    assert_eq!(data(&first).len() + data(&rest).len(), 5 << 20);
    assert!(matches!(rest.last(), Some(Sent::C(Control::Exit(_)))));
}

#[test]
fn a_server_that_comes_after_the_exit_is_greeted_with_it() {
    let mut h = H::plain();
    h.ev(Event::PtyClosed);
    h.exited(Some(2), None);
    let conn = h.accept(Some(UID));
    let Some(Sent::C(Control::HHello(hello))) = h.sent(conn).into_iter().next() else { panic!() };
    assert_eq!(hello.exited.and_then(|e| e.code), Some(2));
}

// ---- keeping a server around ---------------------------------------------------------------------------------------

fn spawns(h: &mut H) -> Vec<usize> {
    h.acts()
        .into_iter()
        .filter_map(|e| if let Effect::SpawnServer { attempt, .. } = e { Some(attempt) } else { None })
        .collect()
}

#[test]
fn with_nobody_connected_a_server_is_started_and_again_after_each_backoff_until_it_gives_up() {
    let mut h = H::plain();
    h.tick(4999);
    assert_eq!(spawns(&mut h), Vec::<usize>::new());
    h.tick(1);
    let mut acts = h.take();
    assert!(acts.contains(&Effect::SpawnServer { argv: vec!["srv".into(), "--recover".into()], attempt: 1 }));
    acts.clear();
    for (wait, attempt) in
        [(1000, 2), (2000, 3), (5000, 4), (10000, 5), (30000, 6), (60000, 7), (60000, 8), (60000, 9), (60000, 10)]
    {
        h.tick(wait - 1);
        assert_eq!(spawns(&mut h), Vec::<usize>::new(), "{attempt}");
        h.tick(1);
        assert_eq!(spawns(&mut h), [attempt]);
    }
    h.tick(60000);
    assert!(h.logs().contains(&"SESSIOND_GAVE_UP"));
    h.tick(3_600_000);
    assert_eq!(spawns(&mut h), Vec::<usize>::new(), "it gave up");
    let conn = h.connect();
    h.ev(Event::ConnClosed(conn));
    h.tick(250);
    assert_eq!(spawns(&mut h), [1], "a server that came resets it");
}

#[test]
fn a_server_that_leaves_is_replaced_quickly_unless_it_keeps_crashing() {
    let mut h = H::plain();
    let conn = h.connect();
    h.tick(20_000);
    h.ev(Event::ConnClosed(conn));
    assert!(h.logs().contains(&"sessiond.disconnected"));
    h.tick(250);
    assert_eq!(spawns(&mut h), [1]);
    let conn = h.connect();
    h.ev(Event::ConnClosed(conn));
    h.tick(250);
    // Starts are counted over the give-up window, whoever came in between.
    assert_eq!(spawns(&mut h), [2], "one short life is not yet a crash loop");
    let conn = h.connect();
    h.ev(Event::ConnClosed(conn));
    h.tick(250);
    assert_eq!(spawns(&mut h), Vec::<usize>::new());
    h.tick(4750);
    assert_eq!(spawns(&mut h), [3], "one that keeps crashing is no emergency");
}

#[test]
fn a_spec_without_a_server_command_starts_none() {
    let v = json!({ "schema": "nmux.holderspec/1", "id": "abcd1", "argv": ["/bin/sh"], "env": {}, "cwd": "/", "cols": 80,
        "rows": 24, "ringBytes": 1024, "sessiondCmd": [], "gen": 1, "runtimeDir": "/tmp/x" });
    let me = Started {
        pid: ME,
        proc_start: None,
        uid: UID,
        child_pid: CHILD,
        child_start: None,
        pts_name: "/dev/pts/9".into(),
        leader_error: None,
    };
    let mut core = Holder::new(&HolderSpec::parse(v.to_string().as_bytes()).unwrap(), me).unwrap();
    let mut now = Now { time: Time::from_ms(0), wall_ms: 0 };
    core.on_event(Event::Started, now);
    for _ in 0..100 {
        now = now.after(10_000);
        core.on_event(Event::Tick, now);
    }
    while let Some(e) = core.next_effect() {
        assert!(!matches!(e, Effect::SpawnServer { .. }), "{e:?}");
    }
}

#[test]
fn the_heartbeat_ends_a_server_that_stops_answering_but_not_for_time_this_process_lost() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.ev(Event::ServerIdentified { pid: 77, start: Some("s".into()) });
    h.tick(5000);
    assert_eq!(h.controls(conn), [Control::Ping { seq: 1 }]);
    h.control(conn, Control::Pong { seq: 1 });
    h.jump(120_000);
    assert!(
        h.controls(conn).contains(&Control::Ping { seq: 2 }),
        "a holder that was stopped does not blame the server"
    );
    h.take();
    h.tick(29_999);
    assert!(!h.acts().iter().any(|e| matches!(e, Effect::DestroyConn(_))));
    h.tick(1);
    let mut acts = h.take();
    assert!(acts.iter().any(|e| matches!(e, Effect::Log(l) if l.ev == "sessiond.pong_timeout")));
    acts.retain(|e| !matches!(e, Effect::Log(_)));
    assert_eq!(acts, [Effect::EndServer { pid: 77, start: "s".into() }, Effect::DestroyConn(conn)]);
}

#[test]
fn a_ping_from_the_server_is_answered() {
    let mut h = H::plain();
    let conn = h.connect();
    h.control(conn, Control::Ping { seq: 1_793_570_400_123 });
    assert_eq!(h.controls(conn), [Control::Pong { seq: 1_793_570_400_123 }]);
}

#[test]
fn a_server_that_takes_nothing_for_30_s_is_ended() {
    let mut h = H::new(8 << 20, &json!({ "pongTimeoutMs": 600_000 }));
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(&vec![b'x'; 5 << 20]);
    h.tick(29_999);
    assert!(!h.acts().contains(&Effect::DestroyConn(conn)));
    h.tick(1);
    let mut acts = h.take();
    assert!(acts.iter().any(|e| matches!(e, Effect::Log(l) if l.ev == "sessiond.stuck")));
    acts.retain(|e| matches!(e, Effect::DestroyConn(_)));
    assert_eq!(acts, [Effect::DestroyConn(conn)]);
}

// ---- the end of a holder ------------------------------------------------------------------------------------------------

fn exits(h: &mut H) -> Vec<Effect> {
    h.acts()
        .into_iter()
        .filter(|e| matches!(e, Effect::Exit { .. } | Effect::CloseListener | Effect::EndConn(_)))
        .collect()
}

#[test]
fn an_exited_child_that_nobody_comes_for_is_given_up_after_the_orphan_timer() {
    let mut h = H::new(1024, &json!({ "orphanExitMs": 600_000, "noConnMs": 600_000 }));
    h.ev(Event::PtyClosed);
    h.exited(Some(0), None);
    h.tick(599_999);
    assert_eq!(exits(&mut h), []);
    h.tick(1);
    let acts = h.take();
    assert!(acts.iter().any(|e| matches!(e, Effect::Log(l) if l.ev == "exit.orphaned")));
    assert!(acts.contains(&Effect::CloseListener));
    assert!(acts.contains(&Effect::Exit { hang_up: false }));
}

#[test]
fn the_orphan_timer_waits_while_a_server_is_there_and_starts_again_when_it_goes() {
    let mut h = H::new(1024, &json!({ "orphanExitMs": 1000, "noConnMs": 600_000, "respawnMs": 600_000 }));
    let conn = h.connect();
    h.ev(Event::PtyClosed);
    h.exited(Some(0), None);
    h.tick(5000);
    assert_eq!(exits(&mut h), []);
    h.ev(Event::ConnClosed(conn));
    h.tick(1000);
    assert!(exits(&mut h).contains(&Effect::Exit { hang_up: false }));
}

#[test]
fn release_after_the_exit_ends_the_connection_and_then_the_holder() {
    let mut h = H::plain();
    let conn = h.connect();
    h.control(conn, Control::Release);
    assert_eq!(exits(&mut h), [], "a child that has not exited is not released");
    h.ev(Event::PtyClosed);
    h.exited(Some(0), None);
    h.control(conn, Control::Release);
    assert_eq!(exits(&mut h), [Effect::CloseListener, Effect::EndConn(conn)]);
    h.tick(49);
    assert_eq!(exits(&mut h), []);
    h.tick(1);
    assert_eq!(exits(&mut h), [Effect::Exit { hang_up: false }]);
}

#[test]
fn sigterm_waits_for_the_child_and_then_gives_up_on_it() {
    let mut h = H::plain();
    h.ev(Event::Sigterm { corroborated: true });
    assert!(h.core.closing());
    assert_eq!(h.logs(), ["sigterm"]);
    h.ev(Event::Sigterm { corroborated: false });
    assert_eq!(h.logs(), Vec::<&str>::new(), "once is enough");
    h.tick(19_999);
    assert_eq!(exits(&mut h), []);
    h.tick(1);
    let acts = h.take();
    assert!(acts.iter().any(|e| matches!(e, Effect::Log(l) if l.ev == "sigterm.child_still_alive")));
    assert!(acts.contains(&Effect::Exit { hang_up: true }), "a child that is still there is hung up");
}

#[test]
fn a_child_that_exits_after_sigterm_ends_the_holder_with_it_and_its_exit_says_shutdown() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.ev(Event::Sigterm { corroborated: true });
    h.ev(Event::PtyClosed);
    h.exited(None, Some(15));
    let exit = exit_of(&h.sent(conn)).cloned().unwrap();
    assert!(exit.shutting_down);
    assert_eq!(exit.signal.as_deref(), Some("SIGTERM"));
    assert_eq!(exits(&mut h), [Effect::CloseListener, Effect::EndConn(conn)]);
    h.tick(50);
    assert_eq!(exits(&mut h), [Effect::Exit { hang_up: false }]);
}

#[test]
fn no_server_is_started_once_sigterm_came() {
    let mut h = H::plain();
    h.ev(Event::Sigterm { corroborated: false });
    h.tick(10_000);
    assert_eq!(spawns(&mut h), Vec::<usize>::new());
}

// ---- what a server asks of the child ---------------------------------------------------------------------------------

#[test]
fn a_resize_is_held_to_1_to_500_and_logged_from_the_end_of_the_ring() {
    let mut h = H::plain();
    let conn = h.connect();
    h.output(b"12345");
    h.control(conn, Control::Resize { cols: 0, rows: 9999, bar: None, over: None });
    assert!(h.acts().contains(&Effect::Resize { cols: 1, rows: 500 }));
    assert_eq!(h.controls(conn), [Control::Resized(nmux_wire::Resized { offset: 5, cols: 1, rows: 500 })]);
    for i in 0..100 {
        h.control(conn, Control::Resize { cols: 100 + i, rows: 30, bar: None, over: None });
    }
    h.ev(Event::ConnClosed(conn));
    let conn = h.accept(Some(UID));
    let Some(Sent::C(Control::HHello(hello))) = h.sent(conn).into_iter().next() else { panic!() };
    assert_eq!(hello.resize_log.len(), 64);
    assert_eq!((hello.resize_log[0].cols, hello.resize_log[0].rows), (80, 24), "the spawn size stays");
    assert_eq!(hello.resize_log[63].cols, 199);
    assert_eq!((hello.pty.cols, hello.pty.rows), (199, 30));
}

#[test]
fn only_sigterm_and_sigcont_are_sent_on_to_the_child() {
    let mut h = H::plain();
    let conn = h.connect();
    h.control(conn, Control::Signal { sig: "SIGTERM".into() });
    h.control(conn, Control::Signal { sig: "SIGCONT".into() });
    h.control(conn, Control::Signal { sig: "SIGINT".into() });
    let acts = h.acts();
    assert_eq!(acts.iter().filter(|e| matches!(e, Effect::SignalChild(_))).count(), 2);
    assert!(acts.contains(&Effect::SignalChild(Signal::Term)) && acts.contains(&Effect::SignalChild(Signal::Cont)));
    let sent = h.controls(conn);
    assert_eq!(serde_json::to_string(&sent[0]).unwrap(), r#"{"t":"ERR","code":"FORBIDDEN","sig":"SIGINT"}"#);
}

#[test]
fn closing_the_master_hangs_the_child_up_and_its_exit_comes_at_once() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.control(conn, Control::CloseMaster);
    let acts = h.take();
    assert!(acts.iter().any(|e| matches!(e, Effect::Log(l) if l.ev == "close_master")));
    assert!(acts.contains(&Effect::HangUp));
    h.exited(None, Some(1));
    assert_eq!(exit_of(&h.sent(conn)).and_then(|e| e.signal.clone()).as_deref(), Some("SIGHUP"));
    h.control(conn, Control::CloseMaster);
    assert!(!h.acts().contains(&Effect::HangUp), "nothing to hang up after the exit");
}

// ---- input --------------------------------------------------------------------------------------------------------------

#[test]
fn written_input_reaches_the_pty_and_a_watched_write_is_reported_once_the_child_has_read_it() {
    let mut h = H::plain();
    let conn = h.connect();
    h.write(conn, b"ls\r", 5, false);
    assert_eq!(h.core.pty_out().backlog(), 3);
    h.tick(0);
    assert!(h.acts().contains(&Effect::ReadInq));
    h.ev(Event::Inq(Ok(0)));
    assert!(h.controls(conn).is_empty(), "still in the pty's backlog");
    assert_eq!(h.pty(), b"ls\r");
    h.tick(10);
    h.ev(Event::Inq(Ok(3)));
    assert!(h.controls(conn).is_empty(), "written, and not read yet");
    h.tick(10);
    h.ev(Event::Inq(Ok(0)));
    assert_eq!(h.controls(conn), [Control::Consumed { watch_id: 5 }]);
    assert!(h.acts().contains(&Effect::CloseSlave), "the slave is let go when nothing is watched");
}

#[test]
fn a_slave_that_cannot_be_read_is_logged_and_tried_again() {
    let mut h = H::plain();
    let conn = h.connect();
    h.write(conn, b"x", 1, false);
    h.tick(0);
    h.take();
    h.ev(Event::Inq(Err("gone".into())));
    assert_eq!(h.logs(), ["watch.poll_failed"]);
    h.tick(10);
    assert!(h.acts().contains(&Effect::ReadInq));
}

#[test]
fn input_after_a_lone_esc_waits_for_it_and_an_esc_never_read_is_reported() {
    let mut h = H::plain();
    let conn = h.connect();
    h.write(conn, b"\x1b", 0, true);
    h.write(conn, b"x", 0, false);
    assert_eq!(h.pty(), b"\x1b");
    h.tick(1499);
    assert_eq!(h.pty(), b"");
    h.tick(1);
    assert_eq!(h.pty(), b"x");
    assert!(
        h.controls(conn)
            .iter()
            .any(|c| serde_json::to_string(c).unwrap() == r#"{"t":"ERR","code":"ESC_HOLD_EXPIRED"}"#)
    );
}

#[test]
fn an_esc_the_child_read_lets_what_follows_go_60_ms_later() {
    let mut h = H::plain();
    let conn = h.connect();
    h.write(conn, b"\x1b", 0, true);
    h.write(conn, b"[A", 0, false);
    assert_eq!(h.pty(), b"\x1b");
    h.tick(0);
    h.ev(Event::Inq(Ok(0)));
    h.tick(59);
    assert_eq!(h.pty(), b"");
    h.tick(1);
    assert_eq!(h.pty(), b"[A");
}

#[test]
fn input_over_the_cap_is_dropped_whole_and_reported() {
    let mut h = H::plain();
    let conn = h.connect();
    h.write(conn, &vec![b'a'; 600_000], 0, false);
    h.write(conn, &vec![b'b'; 600_000], 0, false);
    assert_eq!(
        h.controls(conn).iter().map(|c| serde_json::to_string(c).unwrap()).collect::<Vec<_>>(),
        [r#"{"t":"ERR","code":"WRITE_OVERFLOW"}"#]
    );
    assert_eq!(h.core.pty_out().backlog(), 0, "nothing stale is replayed");
}

// ---- terminal queries -------------------------------------------------------------------------------------------------

#[test]
fn a_cursor_report_is_asked_of_the_server_and_answers_leave_in_order() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(b"\x1b[6n\x1b[c");
    let sent = h.controls(conn);
    assert_eq!(sent, [Control::QueryFwd { id: 1, kind: "CPR".into(), offset: 4 }]);
    assert_eq!(h.pty(), b"");
    h.control(conn, Control::QueryReply { id: 1, bytes: b"\x1b[3;7R".to_vec() });
    assert_eq!(h.pty(), b"\x1b[3;7R\x1b[?1;2c");
    h.control(conn, Control::QueryReply { id: 1, bytes: b"again".to_vec() });
    assert_eq!(h.pty(), b"", "an answer counts once");
}

#[test]
fn the_default_colours_are_answered_as_the_server_last_said_them() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(b"\x1b]11;?\x07");
    assert_eq!(h.pty(), b"", "none were recorded");
    let dark = Colors { fg: Some("rgb:c5c5/c8c8/c6c6".into()), bg: Some("rgb:1e1e/2222/2727".into()) };
    h.control(conn, Control::Colors(dark));
    h.output(b"\x1b]10;?\x07\x1b]11;?\x07");
    assert_eq!(h.pty(), b"\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\\x1b]11;rgb:1e1e/2222/2727\x1b\\");
    h.control(conn, Control::Colors(Colors { fg: Some("rgb:1/2/3".into()), bg: Some("rgb:ffff/ffff/ffff".into()) }));
    h.output(b"\x1b]11;?\x07");
    assert_eq!(h.pty(), b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\");
}

#[test]
fn a_cursor_report_without_an_answer_in_100_ms_is_answered_with_nothing() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(b"\x1b[6n\x1b[c");
    h.tick(99);
    assert_eq!(h.pty(), b"");
    h.tick(1);
    assert_eq!(h.pty(), b"\x1b[?1;2c");
    h.control(conn, Control::QueryReply { id: 1, bytes: b"late".to_vec() });
    assert_eq!(h.pty(), b"");
}

#[test]
fn with_no_server_attached_a_cursor_report_is_answered_with_nothing_at_once() {
    let mut h = H::plain();
    h.output(b"\x1b[6n\x1b[c\x1b[5n");
    assert_eq!(h.pty(), b"\x1b[?1;2c\x1b[0n");
}

#[test]
fn a_server_that_leaves_answers_its_queries_with_nothing() {
    let mut h = H::plain();
    let conn = h.connect();
    h.attach(conn, 0, true);
    h.output(b"\x1b[6n\x1b[?6n\x1b[c");
    assert_eq!(h.controls(conn).len(), 2);
    h.ev(Event::ConnClosed(conn));
    assert_eq!(h.pty(), b"\x1b[?1;2c");
}
