//! Connections over real unix sockets, on the reactor: what `FramedSocket` and `net` did for the Node code.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nmux_io::{Conn, FramedConn, Listener, Reactor, ReadEnd, Time, Token, UnixStream};
use nmux_wire::{Control, Frame};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("nmuxio-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Waits on the reactor until `done`, handing each readiness to `on`.
fn until(reactor: &mut Reactor, mut on: impl FnMut(&nmux_io::Ready), mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        let soon = reactor.now().time.after(50);
        reactor.wait(Some(soon)).unwrap();
        for r in reactor.ready().to_vec() {
            on(&r);
        }
    }
}

#[test]
fn a_listener_takes_the_place_of_a_stale_socket_with_mode_0600_and_accepts() {
    let dir = TempDir::new();
    let path = dir.0.join("pty.sock");
    std::fs::write(&path, "stale").unwrap();
    let mut listener = Listener::bind(&path, 0o600).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let mut reactor = Reactor::new().unwrap();
    listener.register(reactor.registry(), Token(0)).unwrap();
    assert!(listener.accept().unwrap().is_none());
    let mut client = FramedConn::connect(&path).unwrap();
    let mut accepted = None;
    until(
        &mut reactor,
        |_| {},
        || {
            accepted = accepted.take().or_else(|| listener.accept().unwrap());
            accepted.is_some()
        },
    );
    let server = Conn::new(accepted.unwrap());
    assert_eq!(server.peer_uid().unwrap(), nmux_platform::uid());
    client.send_control(&Control::Ping { seq: 1 }).unwrap();
    assert!(client.flush().unwrap());
}

#[test]
fn frames_cross_a_socket_and_the_end_comes_after_them() {
    let (a, b) = UnixStream::pair().unwrap();
    let mut reactor = Reactor::new().unwrap();
    let mut sender = FramedConn::new(a);
    let mut receiver = Conn::new(b);
    sender.conn().register(reactor.registry(), Token(1)).unwrap();
    receiver.register(reactor.registry(), Token(2)).unwrap();
    let big = vec![b'x'; 3 * 1024 * 1024];
    for chunk in big.chunks(256 * 1024) {
        sender.out().data(0, chunk).unwrap();
    }
    sender.send_control(&Control::Pong { seq: 9 }).unwrap();
    sender.end().unwrap();
    assert!(sender.writable_length() > 0, "more than a socket takes at once");
    let mut data = 0;
    let mut pong = false;
    let mut closed = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !closed {
        assert!(Instant::now() < deadline);
        reactor.wait(Some(Time::from_ms(reactor.now().time.ms() + 20))).unwrap();
        for r in reactor.ready().to_vec() {
            if r.token == Token(1) {
                sender.conn().on_ready(&r);
            } else {
                receiver.on_ready(&r);
            }
        }
        sender.flush().unwrap();
        match receiver.read(|f| match f {
            Frame::Data(p) => data += nmux_wire::decode_data(p).unwrap().bytes.len(),
            Frame::Control(Control::Pong { seq: 9 }) => pong = true,
            other => panic!("{other:?}"),
        }) {
            ReadEnd::Open => {}
            ReadEnd::Closed => closed = true,
            ReadEnd::Failed(e) => panic!("{e}"),
        }
    }
    assert_eq!(data, big.len());
    assert!(pong, "the last frame came before the end");
    assert_eq!(sender.writable_length(), 0);
}

#[test]
fn a_bad_frame_fails_the_connection_after_the_good_ones() {
    let (a, b) = UnixStream::pair().unwrap();
    let mut sender = FramedConn::new(a);
    let mut receiver = Conn::new(b);
    sender.send_control(&Control::Ping { seq: 1 }).unwrap();
    // The encoder takes any payload; the decoder refuses a WRITE too short for its head.
    sender.out().frame(nmux_wire::FrameType::Write, b"\x00\x00\x00\x07").unwrap();
    assert!(sender.flush().unwrap());
    let mut pings = 0;
    let end = receiver.read(|f| {
        assert!(matches!(f, Frame::Control(Control::Ping { seq: 1 })));
        pings += 1;
    });
    assert_eq!(pings, 1);
    assert!(matches!(end, ReadEnd::Failed(e) if e.to_string() == "WRITE payload shorter than 5 bytes"));
}
