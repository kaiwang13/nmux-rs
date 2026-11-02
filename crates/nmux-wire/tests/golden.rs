//! Replays what the Node code did: `data/generate.js` encoded and decoded these frames, and made these paths, with the
//! Node modules themselves. Each frame is decoded here, checked against what Node read from it, and encoded again, which
//! must give Node's bytes.

use nmux_wire::{
    Control, ErrorCode, Frame, FrameDecoder, FrameType, Layout, ProtocolError, Write, decode_data, decode_write,
    encode_control, encode_data, encode_frame, encode_write,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Entry {
    name: String,
    hex: String,
    #[serde(rename = "type")]
    frame_type: Option<u8>,
    #[serde(default)]
    typed: bool,
    #[serde(default)]
    exact: bool,
    json: Option<Value>,
    data: Option<DataEntry>,
    write: Option<WriteEntry>,
    payload: Option<String>,
    error: Option<ErrorEntry>,
}

#[derive(Deserialize)]
struct DataEntry {
    offset: u64,
    bytes: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WriteEntry {
    watch_id: u32,
    lone_esc: bool,
    bytes: String,
}

#[derive(Deserialize)]
struct ErrorEntry {
    code: String,
    message: String,
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn entries() -> Vec<Entry> {
    include_str!("data/frames.golden").lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// What decoding `bytes` frame after frame ends in: good frames before a bad one are taken, as Node delivers them.
fn first_error(bytes: &[u8]) -> ProtocolError {
    let mut decoder = FrameDecoder::new();
    let mut used = 0;
    loop {
        match decoder.decode(&bytes[used..]) {
            Ok(Some((_, len))) => used += len,
            Ok(None) => panic!("incomplete, and no error"),
            Err(e) => return e,
        }
    }
}

fn assert_error(e: &ProtocolError, want: &ErrorEntry, name: &str) {
    assert_eq!(e.code.as_str(), want.code, "{name}");
    assert_eq!(e.message, want.message, "{name}");
}

/// The frame encoded again.
fn encoded(frame: &Frame<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    match frame {
        Frame::Control(c) => encode_control(&mut out, c),
        Frame::Input(b) => encode_frame(&mut out, FrameType::Input, b),
        Frame::Output(b) => encode_frame(&mut out, FrameType::Output, b),
        Frame::Data(b) => decode_data(b).and_then(|d| encode_data(&mut out, d.offset, d.bytes)),
        Frame::Write(b) => decode_write(b).and_then(|w| encode_write(&mut out, &w)),
    }
    .unwrap();
    out
}

fn frame_type(frame: &Frame<'_>) -> FrameType {
    match frame {
        Frame::Control(_) => FrameType::Control,
        Frame::Input(_) => FrameType::Input,
        Frame::Output(_) => FrameType::Output,
        Frame::Data(_) => FrameType::Data,
        Frame::Write(_) => FrameType::Write,
    }
}

fn check_frame(e: &Entry, bytes: &[u8]) {
    let (frame, len) = FrameDecoder::new().decode(bytes).unwrap().unwrap_or_else(|| panic!("{}: incomplete", e.name));
    assert_eq!(len, bytes.len(), "{}", e.name);
    assert_eq!(e.frame_type, Some(frame_type(&frame) as u8), "{}", e.name);
    if let Frame::Control(c) = &frame {
        assert_eq!(!matches!(c, Control::Unknown(_)), e.typed, "{}: {c:?}", e.name);
        if let Some(json) = &e.json {
            assert_eq!(&serde_json::to_value(c).unwrap(), json, "{}", e.name);
        }
    }
    if let (Frame::Data(payload), Some(want)) = (&frame, &e.data) {
        let data = decode_data(payload).unwrap();
        assert_eq!((data.offset, data.bytes), (want.offset, &unhex(&want.bytes)[..]), "{}", e.name);
    }
    if let (Frame::Write(payload), Some(want)) = (&frame, &e.write) {
        let write = decode_write(payload).unwrap();
        let expected = Write { watch_id: want.watch_id, lone_esc: want.lone_esc, bytes: &unhex(&want.bytes) };
        assert_eq!(write, expected, "{}", e.name);
    }
    if e.exact {
        assert_eq!(encoded(&frame), bytes, "{}: {}", e.name, String::from_utf8_lossy(&encoded(&frame)));
    }
}

#[test]
fn frames_decode_to_what_node_read_and_encode_to_its_bytes() {
    for e in entries() {
        let bytes = unhex(&e.hex);
        match (&e.error, e.payload.as_deref()) {
            (None, _) => check_frame(&e, &bytes),
            (Some(want), None) => assert_error(&first_error(&bytes), want, &e.name),
            (Some(want), Some("data")) => assert_error(&decode_data(&bytes).unwrap_err(), want, &e.name),
            (Some(want), Some(_)) => assert_error(&decode_write(&bytes).unwrap_err(), want, &e.name),
        }
    }
}

#[test]
fn every_frame_type_and_error_code_is_in_the_golden_file() {
    let entries = entries();
    for t in [FrameType::Control, FrameType::Input, FrameType::Output, FrameType::Data, FrameType::Write] {
        assert!(entries.iter().any(|e| e.frame_type == Some(t as u8)), "{t:?}");
    }
    for code in
        [ErrorCode::Proto, ErrorCode::FrameTooLarge, ErrorCode::JsonTooLarge, ErrorCode::BadJson, ErrorCode::Range]
    {
        assert!(entries.iter().any(|e| e.error.as_ref().is_some_and(|w| w.code == code.as_str())), "{code:?}");
    }
}

#[derive(Deserialize)]
struct PathEntry {
    #[serde(rename = "fn")]
    function: String,
    args: Vec<Value>,
    path: Option<String>,
    error: Option<String>,
}

#[test]
fn layout_makes_the_paths_node_makes_and_refuses_what_it_refuses() {
    let layout = Layout::new("/run/user/1000/nmux");
    for line in include_str!("data/layout.golden").lines() {
        let e: PathEntry = serde_json::from_str(line).unwrap();
        let text = |i: usize| e.args[i].as_str().unwrap();
        let made = match e.function.as_str() {
            "logDir" => Ok(layout.log_dir().to_path_buf()),
            "sessionDir" => layout.session_dir(text(0)),
            "ctlSock" => layout.ctl_sock(text(0)),
            "ptySock" => layout.pty_sock(text(0)),
            "holderLock" => layout.holder_lock(text(0)),
            "sessiondLock" => layout.sessiond_lock(text(0)),
            "holderJson" => layout.holder_json(text(0)),
            "agentLink" => layout.agent_link(text(0)),
            "holderSpec" => layout.holder_spec(text(0), e.args[1].as_u64().unwrap()),
            "logFile" => layout.log_file(text(0), text(1)),
            other => panic!("{other}"),
        };
        match (made, &e.path, &e.error) {
            (Ok(path), Some(want), None) => assert_eq!(path.to_str(), Some(want.as_str()), "{line}"),
            (Err(err), None, Some(want)) => assert_eq!(&err.to_string(), want, "{line}"),
            (made, _, _) => panic!("{line}: {made:?}"),
        }
    }
}
