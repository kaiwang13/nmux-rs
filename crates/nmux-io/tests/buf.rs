//! The buffers of a framed connection: `FramedSocket`'s buffering in `proto.js`, and the decoder's delivery of good frames
//! before a bad one.

use std::io::{self, Write};

use nmux_io::{InBuf, OutBuf, ReadStatus};
use nmux_wire::{Control, Frame, FrameType, encode_frame};

#[derive(Debug, PartialEq)]
enum Got {
    Control(String),
    Data(u64, Vec<u8>),
    Output(Vec<u8>),
}

fn got(frame: Frame<'_>) -> Got {
    match frame {
        Frame::Control(c) => Got::Control(serde_json::to_string(&c).unwrap()),
        Frame::Data(p) => {
            let d = nmux_wire::decode_data(p).unwrap();
            Got::Data(d.offset, d.bytes.to_vec())
        }
        Frame::Output(p) => Got::Output(p.to_vec()),
        other => panic!("{other:?}"),
    }
}

/// A writer that takes a few bytes at a time and then would block.
struct Trickle {
    taken: Vec<u8>,
    room: usize,
}

impl Write for Trickle {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.room == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let n = buf.len().min(self.room).min(3);
        self.room -= n;
        self.taken.extend_from_slice(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn what_is_queued_is_its_writable_length_until_it_is_written() {
    let mut out = OutBuf::new();
    assert!(out.is_empty());
    out.control(&Control::Ping { seq: 1 }).unwrap();
    out.data(7, b"xyz").unwrap();
    let all = out.pending().to_vec();
    assert_eq!(out.len(), all.len());
    let mut w = Trickle { taken: Vec::new(), room: 10 };
    assert!(!out.write_to(&mut w).unwrap(), "it would block");
    assert_eq!(out.len(), all.len() - 10);
    w.room = usize::MAX;
    assert!(out.write_to(&mut w).unwrap());
    assert_eq!(w.taken, all);
    assert!(out.is_empty());
}

#[test]
fn frames_come_whole_whatever_the_reads_and_in_order() {
    let mut bytes = Vec::new();
    encode_frame(&mut bytes, FrameType::Output, b"hello").unwrap();
    nmux_wire::encode_data(&mut bytes, 1 << 40, b"data").unwrap();
    nmux_wire::encode_control(&mut bytes, &Control::Pong { seq: 3 }).unwrap();
    for size in [1, 2, 7, bytes.len()] {
        let mut inbuf = InBuf::new();
        let mut frames = Vec::new();
        for chunk in bytes.chunks(size) {
            inbuf.push(chunk);
            inbuf.frames(|f| frames.push(got(f))).unwrap();
        }
        assert_eq!(
            frames,
            [
                Got::Output(b"hello".to_vec()),
                Got::Data(1 << 40, b"data".to_vec()),
                Got::Control(r#"{"t":"PONG","seq":3}"#.to_owned())
            ],
            "{size}"
        );
        assert!(inbuf.is_empty());
    }
}

#[test]
fn good_frames_before_a_bad_one_are_delivered_then_it_fails_for_good() {
    let mut bytes = Vec::new();
    nmux_wire::encode_control(&mut bytes, &Control::Ping { seq: 1 }).unwrap();
    bytes.extend_from_slice(&[0, 0, 0, 3, 0x10, 0, 0]);
    let mut inbuf = InBuf::new();
    inbuf.push(&bytes);
    let mut frames = Vec::new();
    let err = inbuf.frames(|f| frames.push(got(f))).unwrap_err();
    assert_eq!(frames, [Got::Control(r#"{"t":"PING","seq":1}"#.to_owned())]);
    assert_eq!(err.message, "DATA payload shorter than 8 bytes");
    inbuf.push(&bytes);
    assert!(inbuf.frames(|_| panic!("a failed decoder delivers nothing")).is_err());
}

#[test]
fn reading_says_whether_the_peer_has_more_or_has_gone() {
    let mut inbuf = InBuf::new();
    let mut source: &[u8] = b"";
    assert_eq!(inbuf.read_from(&mut source, 1 << 20).unwrap(), ReadStatus::Closed);
    let mut big = vec![0u8; 300_000];
    encode_frame(&mut big, FrameType::Output, b"x").unwrap();
    let mut source: &[u8] = &big;
    assert_eq!(inbuf.read_from(&mut source, 100_000).unwrap(), ReadStatus::More);
    assert!(inbuf.len() >= 100_000);
}
