//! Control connections against a server that is only frames: one request (`ctlclient.js`), and the long-lived client of the
//! SDK, which holds back events that come before its subscription is answered and connects again when a server goes.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use nmux_client::control::{Incoming, SessionClient};
use nmux_client::ctl::control_request;
use nmux_wire::{Control, Frame, FrameDecoder, FrameType, Res, encode_control, encode_frame};
use serde_json::{Value, json};

/// A socket path short enough for a unix socket, gone when the test is.
struct Sock(PathBuf);

impl Sock {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(format!("/tmp/nmuxc-{name}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Self(path)
    }
}

impl Drop for Sock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One end of a connection, the server's: what it reads, and what it sends.
struct Peer {
    stream: UnixStream,
    buf: Vec<u8>,
}

impl Peer {
    fn control(&mut self) -> Value {
        loop {
            if let Some((frame, len)) = FrameDecoder::new().decode(&self.buf).unwrap() {
                let Frame::Control(c) = frame else { panic!("{frame:?}") };
                let v = serde_json::to_value(&c).unwrap();
                self.buf.drain(..len);
                return v;
            }
            let mut chunk = [0u8; 4096];
            let n = self.stream.read(&mut chunk).unwrap();
            assert!(n > 0, "the client closed");
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    fn send(&mut self, msg: &Control) {
        let mut out = Vec::new();
        encode_control(&mut out, msg).unwrap();
        self.stream.write_all(&out).unwrap();
    }

    fn output(&mut self, text: &str) {
        let mut out = Vec::new();
        encode_frame(&mut out, FrameType::Output, text.as_bytes()).unwrap();
        self.stream.write_all(&out).unwrap();
    }

    fn answer(&mut self, id: &Value, ok: bool, data: Value) {
        let res =
            Res { id: id.clone(), ok, data: Some(data), error: (!ok).then(|| "NONE".to_owned()), ..Res::default() };
        self.send(&Control::Res(res));
    }
}

fn accept(listener: &UnixListener) -> Peer {
    let (stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    Peer { stream, buf: Vec::new() }
}

fn event(name: &str, extra: Value) -> Control {
    let Value::Object(mut fields) = extra else { panic!("an event's fields are an object") };
    fields.remove("event");
    Control::Event(nmux_wire::Event { event: name.to_owned(), fields })
}

#[test]
fn one_request_says_hello_answers_pings_and_keeps_the_text_that_came_before_its_answer() {
    let sock = Sock::new("one");
    let listener = UnixListener::bind(&sock.0).unwrap();
    let server = thread::spawn(move || {
        let mut p = accept(&listener);
        let hello = p.control();
        assert_eq!((hello["role"].clone(), hello["label"].clone()), (json!("control"), json!("history")));
        let req = p.control();
        assert_eq!((req["op"].clone(), req["args"].clone()), (json!("UNWRITTEN"), json!({ "ansi": true })));
        p.send(&Control::Ping { seq: 9 });
        assert_eq!(p.control(), json!({ "t": "PONG", "seq": 9 }));
        p.output("one\n");
        p.output("two\n");
        p.answer(&req["id"], true, json!({ "first": 3, "count": 2 }));
    });
    let r = control_request(&sock.0, "UNWRITTEN", json!({ "ansi": true }), 5000, "history").unwrap();
    server.join().unwrap();
    assert!(r.ok);
    assert_eq!(r.data, json!({ "first": 3, "count": 2 }));
    assert_eq!(r.output, b"one\ntwo\n");
}

#[test]
fn a_request_nobody_answers_says_why() {
    let sock = Sock::new("why");
    let e = control_request(&sock.0, "STATUS", json!({}), 1000, "cli").unwrap_err();
    assert_eq!(e.code, "ENOENT");
    assert_eq!(e.message, format!("connect ENOENT {}", sock.0.display()));
    let listener = UnixListener::bind(&sock.0).unwrap();
    let server = thread::spawn(move || {
        let mut p = accept(&listener);
        p.control();
        p.control();
        thread::sleep(Duration::from_millis(400));
    });
    let started = Instant::now();
    let e = control_request(&sock.0, "STATUS", json!({}), 200, "cli").unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.clone()),
        ("TIMEOUT", format!("no reply from {} within 200 ms", sock.0.display()))
    );
    assert!(started.elapsed() < Duration::from_millis(400));
    server.join().unwrap();
    let e = control_request(&sock.0, "STATUS", json!({}), 1000, "cli").unwrap_err();
    assert_eq!(e.code, "ECONNREFUSED", "a socket nobody listens on");
}

#[test]
fn a_session_client_holds_events_until_it_is_subscribed_and_comes_back_after_its_server_goes() {
    let sock = Sock::new("sdk");
    let listener = UnixListener::bind(&sock.0).unwrap();
    let path = sock.0.clone();
    let server = thread::spawn(move || {
        for round in 0..2 {
            let mut p = accept(&listener);
            assert_eq!(p.control()["flags"], json!({}), "the SDK's HELLO has no flags");
            p.send(&Control::Welcome(nmux_wire::Welcome {
                proto: 1,
                id: "s".to_owned(),
                ..nmux_wire::Welcome::default()
            }));
            let sub = p.control();
            assert_eq!((sub["op"].clone(), sub["args"].clone()), (json!("SUBSCRIBE"), json!({ "events": ["prompt"] })));
            p.send(&event("prompt", json!({ "round": round })));
            p.answer(&sub["id"], true, json!({ "state": "prompt" }));
            if round == 0 {
                // One text answer at a time: the second is asked only once the first is answered.
                let first = p.control();
                assert_eq!(first["op"], "SINCE");
                p.output("since\n");
                p.answer(&first["id"], true, json!({ "top": 0 }));
                let second = p.control();
                assert_eq!(second["op"], "LAST");
                p.output("last\n");
                p.answer(&second["id"], false, Value::Null);
            }
            // Gone: a server that restarts.
        }
        let _ = std::fs::remove_file(&path);
    });
    let mut client = SessionClient::new(&sock.0, "nmux", Some(json!({ "events": ["prompt"] })));
    client.open();
    let deadline = Some(Instant::now() + Duration::from_secs(10));
    let mut next = || client.next(deadline);
    assert!(matches!(next(), Some(Incoming::Up)));
    assert!(matches!(next(), Some(Incoming::Subscribed(v)) if v == json!({ "state": "prompt" })));
    assert!(
        matches!(next(), Some(Incoming::Event(e)) if e["event"] == "prompt" && e["round"] == 0),
        "held, then let go"
    );
    let since = client.request_text("SINCE", json!({ "row": null }), 5000);
    let last = client.request_text("LAST", json!({}), 5000);
    let answers: Vec<_> = (0..2)
        .map(|_| match client.next(deadline) {
            Some(Incoming::Answer { id, result }) => (id, result.unwrap()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(answers[0].0, since);
    assert_eq!(answers[0].1.output, b"since\n");
    assert_eq!(answers[1].0, last);
    assert_eq!(
        (answers[1].1.ok, answers[1].1.error.as_deref(), answers[1].1.output.as_slice()),
        (false, Some("NONE"), &b"last\n"[..])
    );
    assert!(matches!(client.next(deadline), Some(Incoming::Down)));
    assert!(matches!(client.next(deadline), Some(Incoming::Up)), "it connects again by itself");
    assert!(matches!(client.next(deadline), Some(Incoming::Subscribed(_))));
    client.close();
    server.join().unwrap();
    let mut idle = SessionClient::new(&sock.0, "nmux", None);
    let id = idle.request("STATUS", json!({}), 1000);
    assert!(
        matches!(idle.next(None), Some(Incoming::Answer { id: got, result: Err(e) }) if got == id && e.code == "DOWN")
    );
}
