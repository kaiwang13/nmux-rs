//! `test/unit/framing.test.js`. The Node decoder keeps the bytes it was given; this one reads the caller's buffer, so the
//! tests of its copies become tests of a caller that keeps and compacts a buffer of its own.

use nmux_wire::{
    Control, ErrorCode, Frame, FrameDecoder, FrameType, MAX_FRAME, MAX_JSON, encode_control, encode_frame,
};
use serde_json::json;

fn frame(frame_type: FrameType, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    encode_frame(&mut out, frame_type, payload).unwrap();
    out
}

fn control(message: &Control) -> Vec<u8> {
    let mut out = Vec::new();
    encode_control(&mut out, message).unwrap();
    out
}

fn raw(type_byte: u8, body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 1).unwrap().to_be_bytes().to_vec();
    out.push(type_byte);
    out.extend_from_slice(body);
    out
}

/// A frame that owns its payload, to outlive the buffer it came from.
#[derive(Debug, PartialEq)]
enum Owned {
    Control(Box<Control>),
    Binary(FrameType, Vec<u8>),
}

impl From<Frame<'_>> for Owned {
    fn from(frame: Frame<'_>) -> Self {
        match frame {
            Frame::Control(c) => Self::Control(Box::new(c)),
            Frame::Input(b) => Self::Binary(FrameType::Input, b.to_vec()),
            Frame::Output(b) => Self::Binary(FrameType::Output, b.to_vec()),
            Frame::Data(b) => Self::Binary(FrameType::Data, b.to_vec()),
            Frame::Write(b) => Self::Binary(FrameType::Write, b.to_vec()),
        }
    }
}

/// A connection's read side: bytes arrive in chunks, are decoded from its buffer, and what is decoded is dropped.
#[derive(Default)]
struct Reader {
    buf: Vec<u8>,
    decoder: FrameDecoder,
}

impl Reader {
    fn push(&mut self, chunk: &[u8]) -> Result<Vec<Owned>, nmux_wire::ProtocolError> {
        self.buf.extend_from_slice(chunk);
        let mut frames = Vec::new();
        let mut used = 0;
        while let Some((frame, len)) = self.decoder.decode(&self.buf[used..])? {
            frames.push(frame.into());
            used += len;
        }
        self.buf.drain(..used);
        Ok(frames)
    }
}

fn decode_all(bytes: &[u8]) -> Result<Vec<Owned>, nmux_wire::ProtocolError> {
    Reader::default().push(bytes)
}

#[test]
fn constants() {
    assert_eq!(MAX_FRAME, 1_048_576);
    assert_eq!(MAX_JSON, 65536);
}

#[test]
fn layout_is_length_of_type_and_payload_then_type_then_payload() {
    assert_eq!(frame(FrameType::Output, b"hi"), [0, 0, 0, 3, 0x03, 0x68, 0x69]);
    let j = control(&Control::Ping { seq: 1 });
    assert_eq!(u32::from_be_bytes(j[..4].try_into().unwrap()) as usize, j.len() - 4);
    assert_eq!(j[4], 0x01);
    assert_eq!(&j[5..], br#"{"t":"PING","seq":1}"#);
}

fn hello() -> Control {
    serde_json::from_value(json!({ "t": "HELLO", "proto": 1, "label": "vscode ✓" })).unwrap()
}

#[test]
fn every_type_round_trips_whole_byte_at_a_time_and_split_anywhere() {
    let all = [
        control(&hello()),
        frame(FrameType::Input, &[0x1b, 0x5b, 0x41]),
        frame(FrameType::Output, b""),
        frame(FrameType::Data, b"offset--data"),
        frame(FrameType::Write, b"head-write"),
    ]
    .concat();
    let expect = vec![
        Owned::Control(Box::new(hello())),
        Owned::Binary(FrameType::Input, vec![0x1b, 0x5b, 0x41]),
        Owned::Binary(FrameType::Output, vec![]),
        Owned::Binary(FrameType::Data, b"offset--data".to_vec()),
        Owned::Binary(FrameType::Write, b"head-write".to_vec()),
    ];
    assert_eq!(decode_all(&all).unwrap(), expect);
    let mut reader = Reader::default();
    let got: Vec<Owned> = all.iter().flat_map(|b| reader.push(&[*b]).unwrap()).collect();
    assert_eq!(got, expect);
    for i in 1..all.len() {
        let mut reader = Reader::default();
        let mut got = reader.push(&all[..i]).unwrap();
        got.extend(reader.push(&all[i..]).unwrap());
        assert_eq!(got, expect, "split at {i}");
    }
}

#[test]
fn the_largest_frame_is_taken_and_one_byte_more_is_refused_both_ways() {
    let big = vec![0x61; MAX_FRAME - 1];
    let decoded = decode_all(&frame(FrameType::Output, &big)).unwrap();
    assert_eq!(decoded, [Owned::Binary(FrameType::Output, big)]);
    let mut out = vec![9];
    let err = encode_frame(&mut out, FrameType::Output, &vec![0; MAX_FRAME]).unwrap_err();
    assert_eq!(err.code, ErrorCode::FrameTooLarge);
    assert_eq!(out, [9], "nothing is appended");
    let mut head = u32::try_from(MAX_FRAME + 1).unwrap().to_be_bytes().to_vec();
    head.push(0x03);
    assert_eq!(decode_all(&head).unwrap_err().code, ErrorCode::FrameTooLarge);
}

#[test]
fn json_over_64_kib_is_refused_on_encode_and_on_decode_before_the_body_arrives() {
    let mut fields = serde_json::Map::new();
    fields.insert("s".to_owned(), "x".repeat(MAX_JSON).into());
    let mut out = vec![9];
    let err = encode_control(&mut out, &Control::Unknown(fields)).unwrap_err();
    assert_eq!(err.code, ErrorCode::JsonTooLarge);
    assert_eq!(out, [9], "nothing is appended");
    let mut head = u32::try_from(MAX_JSON + 2).unwrap().to_be_bytes().to_vec();
    head.push(0x01);
    assert_eq!(decode_all(&head).unwrap_err().code, ErrorCode::JsonTooLarge);
}

#[test]
fn bad_json_json_that_is_no_object_an_unknown_type_and_a_zero_length() {
    assert_eq!(decode_all(&raw(0x01, b"{nope")).unwrap_err().code, ErrorCode::BadJson);
    assert_eq!(decode_all(&raw(0x01, b"[1,2]")).unwrap_err().code, ErrorCode::BadJson);
    assert_eq!(decode_all(&raw(0x7f, b"x")).unwrap_err().code, ErrorCode::Proto);
    assert_eq!(decode_all(&[0, 0, 0, 0, 1]).unwrap_err().code, ErrorCode::Proto);
}

#[test]
fn a_failed_decoder_stays_failed() {
    let mut reader = Reader::default();
    assert_eq!(reader.push(&[0, 0, 0, 2, 0x77, 0]).unwrap_err().code, ErrorCode::Proto);
    let err = reader.decoder.decode(&frame(FrameType::Output, b"ok")).unwrap_err();
    assert_eq!((err.code, err.message.as_str()), (ErrorCode::Proto, "decoder already failed"));
}

#[test]
fn a_partial_frame_waits_in_the_callers_buffer_and_decodes_whole_once_the_rest_arrives() {
    let payload = b"hello world";
    let bytes = frame(FrameType::Output, payload);
    assert_eq!(bytes.len(), 16);
    let mut reader = Reader::default();
    assert_eq!(reader.push(&bytes[..14]).unwrap(), []);
    assert_eq!(reader.buf.len(), 14, "nothing is taken before the frame is whole");
    assert_eq!(reader.push(&bytes[14..]).unwrap(), [Owned::Binary(FrameType::Output, payload.to_vec())]);
    assert_eq!(reader.buf, b"");
}

#[test]
fn a_binary_payload_is_a_slice_of_the_callers_buffer() {
    let bytes = frame(FrameType::Data, b"the payload data, on purpose");
    let (decoded, _) = FrameDecoder::new().decode(&bytes).unwrap().unwrap();
    let Frame::Data(payload) = decoded else { panic!("{decoded:?}") };
    assert_eq!(payload.as_ptr_range(), bytes[5..].as_ptr_range());
}

#[test]
fn a_1_mib_frame_delivered_in_1_kib_chunks_decodes_in_linear_time() {
    let bytes = frame(FrameType::Data, &vec![7; MAX_FRAME - 1]);
    let started = std::time::Instant::now();
    let mut reader = Reader::default();
    let got: Vec<Owned> = bytes.chunks(1024).flat_map(|c| reader.push(c).unwrap()).collect();
    assert_eq!(got.len(), 1);
    assert!(started.elapsed().as_millis() < 2000, "took {:?}", started.elapsed());
}

#[test]
fn a_data_or_write_frame_too_short_for_its_head_is_refused_after_the_good_frames_before_it() {
    for (frame_type, head, name) in [(FrameType::Data, 8, "DATA"), (FrameType::Write, 5, "WRITE")] {
        let ping = Control::Ping { seq: 1 };
        let bytes = [control(&ping), frame(frame_type, &vec![0; head - 1])].concat();
        let mut decoder = FrameDecoder::new();
        let (first, len) = decoder.decode(&bytes).unwrap().unwrap();
        assert_eq!(first, Frame::Control(ping));
        let err = decoder.decode(&bytes[len..]).unwrap_err();
        assert_eq!((err.code, err.message), (ErrorCode::Proto, format!("{name} payload shorter than {head} bytes")));
        let short_head = &frame(frame_type, &vec![0; head - 1])[..5];
        assert_eq!(decode_all(short_head).unwrap_err().code, ErrorCode::Proto, "refused before the body is waited for");
        assert_eq!(decode_all(&frame(frame_type, &vec![0; head])).unwrap().len(), 1, "exactly the head is enough");
    }
}
