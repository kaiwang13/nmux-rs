//! `test/unit/keys.test.js`

use nmux_vt::keys::{KeyClass, KeyEvent, KeyState, classify, decode_input_token, decode_key, decode_win32};
use nmux_vt::{InputKind, InputTokenizer};

/// A key class, or one of the marks a paste leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Key(KeyClass),
    PasteStart,
    Paste,
    PasteEnd,
}

/// Tokenizes the chunks as the server does and decodes every key token. Paste content is one `Paste`, however many tokens.
fn classes_of(chunks: &[&[u8]]) -> Vec<Class> {
    let mut tok = InputTokenizer::default();
    let mut state = KeyState::default();
    let mut out = Vec::new();
    let mut on_token = |t: nmux_vt::InputToken<'_>| match t.kind {
        InputKind::PasteStart => out.push(Class::PasteStart),
        InputKind::PasteEnd => out.push(Class::PasteEnd),
        InputKind::PasteData if out.last() == Some(&Class::Paste) => {}
        InputKind::PasteData => out.push(Class::Paste),
        InputKind::Seq | InputKind::LoneEsc => {
            out.extend(decode_input_token(&t.seq(), &mut state).iter().map(|ev| Class::Key(classify(ev))));
        }
    };
    for chunk in chunks {
        tok.feed(chunk, 0, &mut on_token);
    }
    tok.on_timer(40, &mut on_token); // flushes a trailing lone ESC
    out
}

/// Whole, every 2-way split and byte at a time must classify identically.
fn assert_classes(name: &str, input: &[u8], expected: &[Class]) {
    assert_eq!(classes_of(&[input]), expected, "{name}: whole");
    for i in 1..input.len() {
        let (a, b) = input.split_at(i);
        assert_eq!(classes_of(&[a, b]), expected, "{name}: split at {i}");
    }
    let bytes: Vec<&[u8]> = input.chunks(1).collect();
    assert_eq!(classes_of(&bytes), expected, "{name}: byte at a time");
}

const Z: Class = Class::Key(KeyClass::Z);
const Q: Class = Class::Key(KeyClass::Q);
const C: Class = Class::Key(KeyClass::C);
const D: Class = Class::Key(KeyClass::D);
const OTHER: Class = Class::Key(KeyClass::Other);
const PRINTABLE: Class = Class::Key(KeyClass::Printable);
const RETURN: Class = Class::Key(KeyClass::Return);
const BACKSPACE: Class = Class::Key(KeyClass::Backspace);
const IGNORED: Class = Class::Key(KeyClass::Ignored);
const ESC: Class = Class::Key(KeyClass::Esc);

const SS3_AND_UTF8: &[u8] = "\x1bOP你🙂".as_bytes();

/// Name, bytes, classes. The first group each once suspended or exited a filtered program.
const CORPUS: &[(&str, &[u8], &[Class])] = &[
    ("kitty ctrl+shift+z", b"\x1b[122;6u", &[Z]),
    ("kitty uppercase code ctrl+Z", b"\x1b[90;5u", &[Z]),
    ("kitty uppercase code ctrl+shift+Z", b"\x1b[90;6u", &[Z]),
    ("kitty non-Latin layout base key z", b"\x1b[1103::122;5u", &[Z]),
    ("modifyOtherKeys ctrl+shift+Z", b"\x1b[27;6;90~", &[Z]),
    ("kitty non-Latin layout base key c", b"\x1b[1089::99;5u", &[C]),
    ("modifyOtherKeys ctrl+shift+C", b"\x1b[27;6;67~", &[C]),
    ("kitty uppercase code ctrl+C", b"\x1b[67;5u", &[C]),
    ("win32 ctrl+c repeat 2", b"\x1b[67;46;3;1;8;2_", &[C, C]),
    ("win32 Uc=26 without ctrl state", b"\x1b[90;44;26;1;0;1_", &[Z]),
    ("win32 four params Uc=26", b"\x1b[0;0;26;1_", &[Z]),
    ("win32 Alt-numpad key-up Vk=18 Uc=26", b"\x1b[18;0;26;0;0;1_", &[Z]),
    ("win32 Uc=0 Vk=Z with ctrl", b"\x1b[90;44;0;1;8;1_", &[Z]),
    ("win32 Uc=c with ctrl", b"\x1b[67;46;99;1;8;1_", &[C]),
    // the spike's keyfilter corpus
    ("raw ctrl+z", b"\x1a", &[Z]),
    ("kitty ctrl+z", b"\x1b[122;5u", &[Z]),
    ("kitty ctrl+z with capslock bit", b"\x1b[122;69u", &[Z]),
    ("kitty ctrl+shift+z shifted key", b"\x1b[122:90;6u", &[Z]),
    ("modifyOtherKeys ctrl+z", b"\x1b[27;5;122~", &[Z]),
    ("win32 ctrl+z", b"\x1b[90;44;26;1;8;1_", &[Z]),
    ("raw ctrl+backslash", b"\x1c", &[Q]),
    ("kitty ctrl+backslash", b"\x1b[92;5u", &[Q]),
    ("win32 ctrl+backslash", b"\x1b[220;43;92;1;8;1_", &[Q]),
    ("double ctrl+c", b"\x03\x03", &[C, C]),
    ("kitty ctrl+d twice", b"\x1b[100;5u\x1b[100;5u", &[D, D]),
    ("ctrl+c then ctrl+d", b"\x03\x04", &[C, D]),
    // ignored forms: they decode to nothing dangerous
    ("kitty release event :3u", b"\x1b[122;5:3u", &[OTHER]),
    ("kitty press event :1u", b"\x1b[122;5:1u", &[OTHER]),
    ("ESC 0x1a", b"\x1b\x1a", &[IGNORED]),
    ("ESC 0x03", b"\x1b\x03", &[IGNORED]),
    ("8-bit 0x9a", b"\x9a", &[OTHER]),
    ("modifyOtherKeys with code 26", b"\x1b[27;5;26~", &[OTHER]),
    ("win32 key-up of ctrl+z", b"\x1b[90;44;26;0;8;1_", &[]),
    // paste is never classified
    (
        "paste containing 0x1a and 0x03",
        b"\x1b[200~a\x1ab\x03\x03c\x1c\x1b[122;5ud\x1b[201~",
        &[Class::PasteStart, Class::Paste, Class::PasteEnd],
    ),
    // ordinary keys
    ("typed /exit", b"/exit\r", &[OTHER, PRINTABLE, PRINTABLE, PRINTABLE, PRINTABLE, RETURN]),
    ("plain z, Z, alt+z", b"zZ\x1bz\x1b[122;3u", &[PRINTABLE, PRINTABLE, OTHER, OTHER]),
    ("arrows and delete", b"\x1b[A\x1b[1;5C\x1b[3~", &[OTHER, OTHER, OTHER]),
    ("alt+backspace then ctrl+h", b"\x1b\x7f\x08", &[BACKSPACE, BACKSPACE]),
    ("lone escape", b"\x1b", &[ESC]),
    ("SS3 F1 and UTF-8", SS3_AND_UTF8, &[OTHER, OTHER, OTHER]),
    ("focus and SGR mouse", b"\x1b[I\x1b[<0;10;5M", &[OTHER, OTHER]),
    ("DA1 reply from a terminal", b"\x1b[?62;22c", &[OTHER]),
    ("LF is enter", b"\n", &[RETURN]),
];

#[test]
fn decoder_corpus() {
    for (name, input, expected) in CORPUS {
        assert_classes(name, input, expected);
    }
}

fn ev(name: &str) -> KeyEvent {
    KeyEvent { name: Some(name.to_owned()), ..KeyEvent::default() }
}

#[test]
fn classify_table() {
    use KeyClass::{Backspace, C, D, Esc, Ignored, Other, Printable, Q, Return, Z};
    let ctrl = |name| KeyEvent { ctrl: true, ..ev(name) };
    let meta = |name| KeyEvent { meta: true, ..ev(name) };
    let sequence = |s: &str| KeyEvent { sequence: s.to_owned(), ..ev("") };
    assert_eq!(classify(&ctrl("z")), Z);
    assert_eq!(classify(&KeyEvent { meta: true, ..ctrl("z") }), Z);
    assert_eq!(classify(&ctrl("\\")), Q);
    assert_eq!(classify(&ctrl("c")), C);
    assert_eq!(classify(&ctrl("d")), D);
    assert_eq!(classify(&ev("escape")), Esc);
    assert_eq!(classify(&meta("escape")), Other);
    assert_eq!(classify(&ev("return")), Return);
    assert_eq!(classify(&ev("enter")), Return);
    assert_eq!(classify(&meta("backspace")), Backspace);
    assert_eq!(classify(&ev("q")), Printable);
    assert_eq!(classify(&meta("q")), Other);
    assert_eq!(classify(&ctrl("q")), Other);
    assert_eq!(classify(&ev("number")), Other, "digits are named \"number\"");
    assert_eq!(classify(&ev("space")), Other);
    assert_eq!(classify(&sequence("\x1b\x1a")), Ignored);
    assert_eq!(classify(&sequence("\x1b\x1c")), Ignored);
    assert_eq!(classify(&sequence("/")), Other);
    assert_eq!(classify(&KeyEvent { name: None, sequence: "\x1b[27;5;26~".to_owned(), ..ev("") }), Other);
}

fn name_of(seq: &str) -> Option<String> {
    decode_key(seq).name
}

#[test]
fn legacy_names_spot_checks() {
    let z = KeyEvent { ctrl: true, sequence: "\x1a".to_owned(), ..ev("z") };
    assert_eq!(decode_key("\x1a"), z);
    assert_eq!(name_of("\r").as_deref(), Some("return"));
    assert!(decode_key("\x1b\r").meta);
    assert!(decode_key("A").shift);
    assert_eq!(name_of("\x1bb").as_deref(), Some("left"));
    let left = KeyEvent { ctrl: true, sequence: "\x1b[1;5D".to_owned(), ..ev("left") };
    assert_eq!(decode_key("\x1b[1;5D"), left);
    assert!(decode_key("\x1b\x1b[A").option);
    assert_eq!(name_of("\x1b[<64;1;1M").as_deref(), Some("wheelup"));
    assert_eq!(name_of("\x1b[<0;1;1M").as_deref(), Some("mouse"));
    assert_eq!(name_of("\x1b[<64;-2;-9M").as_deref(), Some("wheelup"), "negative coords: a drag past the origin");
    assert_eq!(name_of("\x1b[<0;-5;3m").as_deref(), Some("mouse"));
    assert_eq!(name_of("").as_deref(), Some(""));
}

#[test]
fn win32_keeps_high_surrogates_across_tokens() {
    let mut state = KeyState::default();
    assert_eq!(decode_input_token("\x1b[0;0;55357;1;0;1_", &mut state), Vec::<KeyEvent>::new());
    assert_eq!(state.high_surrogate, Some(0xd83d));
    let events = decode_input_token("\x1b[0;0;56832;1;0;1_", &mut state);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].sequence, "😀");
    assert_eq!(state.high_surrogate, None);
    assert_eq!(decode_win32("not win32", None), None);
    let w = decode_win32("\x1b[38;0;0;1;8;3_", None).unwrap();
    assert_eq!(w.sequences, ["\x1b[1;5A", "\x1b[1;5A", "\x1b[1;5A"]);
    assert_eq!(w.high_surrogate, None);
}

#[test]
fn a_character_code_wraps_at_16_bits_so_a_big_one_is_still_ctrl_z() {
    assert_eq!(classify(&decode_input_token("\x1b[0;0;65562;1;0;1_", &mut KeyState::default())[0]), KeyClass::Z);
}
