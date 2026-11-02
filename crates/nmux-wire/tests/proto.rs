//! `test/unit/proto.test.js`. Its tests of `FramedSocket` belong with the reactor, which owns sockets; these are the
//! codecs.

use nmux_wire::{
    CTL_PROTO, Control, Data, ErrorCode, Frame, FrameDecoder, FrameType, HHello, HOLDER_PROTO, Hello, Lflag, Write,
    decode_data, decode_write, encode_control, encode_data, encode_write,
};

#[test]
fn frame_type_numbers_and_protocol_versions() {
    let types = [FrameType::Control, FrameType::Input, FrameType::Output, FrameType::Data, FrameType::Write];
    assert_eq!(types.map(|t| t as u8), [0x01, 0x02, 0x03, 0x10, 0x11]);
    assert!(types.iter().all(|&t| FrameType::from_u8(t as u8) == Some(t)));
    assert_eq!(FrameType::from_u8(0x04), None);
    assert_eq!(CTL_PROTO, 1);
    assert_eq!(HOLDER_PROTO, 1);
}

fn data_frame(offset: u64, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    encode_data(&mut out, offset, bytes).unwrap();
    out
}

#[test]
fn data_is_a_u64be_offset_and_bytes_including_offsets_beyond_2_32() {
    let f = data_frame((1 << 40) + 5, b"xyz");
    assert_eq!(f[4], 0x10);
    assert_eq!(f[5..13], [0, 0, 1, 0, 0, 0, 0, 5]);
    assert_eq!(decode_data(&f[5..]).unwrap(), Data { offset: (1 << 40) + 5, bytes: b"xyz" });
    assert_eq!(decode_data(&data_frame(0, b"")[5..]).unwrap(), Data { offset: 0, bytes: b"" });
    let mut out = Vec::new();
    assert_eq!(encode_data(&mut out, 1 << 53, b"").unwrap_err().code, ErrorCode::Range, "past what Node holds exactly");
    assert_eq!(out, b"");
    assert_eq!(decode_data(&[0; 7]).unwrap_err().code, ErrorCode::Range);
    assert_eq!(decode_data(&[0xff; 8]).unwrap_err().code, ErrorCode::Range);
}

#[test]
fn write_is_a_u32be_watch_id_a_flags_byte_and_bytes() {
    let mut out = Vec::new();
    encode_write(&mut out, &Write { watch_id: 7, lone_esc: true, bytes: &[0x1b] }).unwrap();
    assert_eq!(out[4..], [0x11, 0, 0, 0, 7, 1, 0x1b]);
    assert_eq!(decode_write(&out[5..]).unwrap(), Write { watch_id: 7, lone_esc: true, bytes: &[0x1b] });
    out.clear();
    encode_write(&mut out, &Write { bytes: b"a", ..Write::default() }).unwrap();
    assert_eq!(decode_write(&out[5..]).unwrap(), Write { watch_id: 0, lone_esc: false, bytes: b"a" });
    assert!(!decode_write(&[0, 0, 0, 0, 0xfe]).unwrap().lone_esc, "only bit 0 counts");
    assert_eq!(decode_write(&[0; 4]).unwrap_err().code, ErrorCode::Range);
}

fn round_trip(message: &Control) -> Control {
    let mut out = Vec::new();
    encode_control(&mut out, message).unwrap();
    match FrameDecoder::new().decode(&out).unwrap() {
        Some((Frame::Control(c), len)) if len == out.len() => c,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_control_client_greets_as_ctlclient_does() {
    let mut out = Vec::new();
    encode_control(&mut out, &Control::Hello(Hello::control(4242, "cli"))).unwrap();
    let json = r#"{"t":"HELLO","proto":1,"role":"control","cols":0,"rows":0,"cursorRow":0,"focus":false,"tty":null,"pid":4242,"label":"cli","termProgram":null,"flags":{"shrink":false,"allowSetup":false}}"#;
    assert_eq!(&out[5..], json.as_bytes());
}

#[test]
fn the_holders_frozen_names_are_written_and_read_as_child() {
    let mut hello = HHello { generation: 3, ..HHello::default() };
    hello.child.pid = 101;
    let mut out = Vec::new();
    encode_control(&mut out, &Control::HHello(hello.clone())).unwrap();
    let text = String::from_utf8_lossy(&out[5..]).into_owned();
    assert!(text.ends_with(r#""claude":{"pid":101,"procStart":null}}"#), "{text}");
    assert!(text.contains(r#""gen":3"#), "{text}");
    assert_eq!(round_trip(&Control::HHello(hello.clone())), Control::HHello(hello));
    let lflag = Lflag { icanon: true, fg_is_child: true, fg: Some(9), ..Lflag::default() };
    out.clear();
    encode_control(&mut out, &Control::Lflag(lflag)).unwrap();
    let json = r#"{"t":"LFLAG","icanon":true,"isig":false,"echo":false,"fgIsClaude":true,"fg":9}"#;
    assert_eq!(&out[5..], json.as_bytes());
}

#[test]
fn a_query_reply_carries_its_bytes_as_base64() {
    let reply = Control::QueryReply { id: 1, bytes: b"\x1b[12;1R".to_vec() };
    let mut out = Vec::new();
    encode_control(&mut out, &reply).unwrap();
    assert_eq!(&out[5..], br#"{"t":"QUERY_REPLY","id":1,"bytes":"G1sxMjsxUg=="}"#);
    for n in 0..8 {
        let bytes: Vec<u8> = (0..n).map(|i| i * 37).collect();
        assert_eq!(
            round_trip(&Control::QueryReply { id: 2, bytes: bytes.clone() }),
            Control::QueryReply { id: 2, bytes }
        );
    }
}

#[test]
fn a_message_from_the_future_survives_with_all_its_fields_in_order() {
    let json = r#"{"t":"FUTURE","z":1,"a":{"y":2,"b":[3]}}"#;
    let mut framed = u32::try_from(json.len() + 1).unwrap().to_be_bytes().to_vec();
    framed.push(1);
    framed.extend_from_slice(json.as_bytes());
    let Some((Frame::Control(message), _)) = FrameDecoder::new().decode(&framed).unwrap() else { panic!() };
    assert!(matches!(message, Control::Unknown(_)));
    let mut out = Vec::new();
    encode_control(&mut out, &message).unwrap();
    assert_eq!(out, framed);
}
