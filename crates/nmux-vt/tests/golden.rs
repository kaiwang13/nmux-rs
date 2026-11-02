//! Replays what the Node code did: `data/generate.js` ran it on these inputs and wrote down everything it said. Nothing here
//! is expected by hand, so a difference is a difference from the reference.

use std::borrow::Cow;
use std::fmt::Write;

use nmux_vt::keys::{KeyEvent, KeyState, classify, decode_input_token, decode_key, decode_win32};
use nmux_vt::marks::{MarkKind, parse_mark};
use nmux_vt::seq::{self, RowForm, ScrollbackHostile};
use nmux_vt::{InputKind, InputToken, InputTokenizer, Kind, Lexer, ModeState, Token};

const LEXER: &str = include_str!("data/lexer.golden");
const MODES: &str = include_str!("data/modes.golden");
const MARKS: &str = include_str!("data/marks.golden");
const KEYS: &str = include_str!("data/keys.golden");
const INPUT: &str = include_str!("data/input.golden");

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return ".".to_owned();
    }
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "{b:02x}").unwrap();
        s
    })
}

fn unhex(s: &str) -> Vec<u8> {
    if s == "." {
        return Vec::new();
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn text(bytes: Option<&[u8]>) -> String {
    bytes.map_or("-".to_owned(), hex)
}

fn lossy(bytes: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(bytes).into_owned().into_bytes()
}

fn or_dash<T: ToString>(value: Option<T>) -> String {
    value.map_or("-".to_owned(), |v| v.to_string())
}

fn flag(on: bool) -> u8 {
    u8::from(on)
}

fn kind_fields(kind: &Kind<'_>) -> (&'static str, [String; 5]) {
    let none = || "-".to_owned();
    let string = |name, data: &[u8]| (name, [none(), none(), none(), none(), hex(&lossy(data))]);
    let bare = |name| (name, [none(), none(), none(), none(), none()]);
    match *kind {
        Kind::Text { .. } => bare("text"),
        Kind::C0(_) => bare("c0"),
        Kind::Partial => bare("partial"),
        Kind::Esc { intermediates, final_byte } => {
            ("esc", [none(), none(), hex(intermediates), hex(&[final_byte]), none()])
        }
        Kind::Ss3 { final_byte } => ("ss3", [none(), none(), none(), hex(&[final_byte]), none()]),
        Kind::Csi(c) => {
            let prefix = text(c.prefix.as_ref().map(std::slice::from_ref));
            ("csi", [prefix, hex(c.params.as_bytes()), hex(c.intermediates), hex(&[c.final_byte]), none()])
        }
        Kind::Osc(data) => string("osc", data),
        Kind::Dcs(data) => string("dcs", data),
        Kind::Sos(data) => string("sos", data),
        Kind::Pm(data) => string("pm", data),
        Kind::Apc(data) => string("apc", data),
    }
}

fn hostile_name(h: ScrollbackHostile) -> &'static str {
    match h {
        ScrollbackHostile::Ed2 => "ED2",
        ScrollbackHostile::Ed3 => "ED3",
        ScrollbackHostile::Ris => "RIS",
        ScrollbackHostile::Decstbm => "DECSTBM",
        ScrollbackHostile::Su => "SU",
        ScrollbackHostile::Sd => "SD",
        ScrollbackHostile::Alt47 => "ALT47",
        ScrollbackHostile::Alt1047 => "ALT1047",
    }
}

fn form_name(form: RowForm) -> &'static str {
    match form {
        RowForm::Home => "home",
        RowForm::Cup => "cup",
        RowForm::Hvp => "hvp",
        RowForm::Vpa => "vpa",
    }
}

fn classified(t: &Token<'_>) -> String {
    let dec = seq::dec_private(t).map(|d| {
        let modes: Vec<String> = d.modes().map(|m| m.to_string()).collect();
        format!("{}:{}", if d.set { "set" } else { "reset" }, modes.join(","))
    });
    let row = seq::absolute_row(t).map(|r| format!("{}:{}:{}", form_name(r.form), r.row, or_dash(r.col)));
    let region = seq::scroll_region(t).map(|r| format!("{}:{}", r.top, or_dash(r.bottom)));
    [
        or_dash(seq::query_kind(t).map(seq::QueryKind::as_str)),
        or_dash(dec),
        or_dash(row),
        flag(seq::is_decsc(t)).to_string(),
        flag(seq::is_decrc(t)).to_string(),
        or_dash(seq::osc_number(t)),
        flag(seq::is_erase_line_2(t)).to_string(),
        flag(seq::is_cursor_down_1(t)).to_string(),
        flag(seq::is_bare_home(t)).to_string(),
        or_dash(region),
        or_dash(seq::is_scrollback_hostile(t).map(hostile_name)),
    ]
    .join(" ")
}

fn token_line(t: &Token<'_>) -> String {
    let (kind, fields) = kind_fields(&t.kind);
    format!("t {kind} {} {} {} {} {}", t.start, t.end(), hex(t.raw), fields.join(" "), classified(t))
}

/// Golden lines grouped into cases, each starting with a line for which `starts` is true.
fn cases<'a>(golden: &'a str, starts: impl Fn(&str) -> bool + 'a) -> impl Iterator<Item = Vec<&'a str>> + 'a {
    let mut lines = golden.lines().peekable();
    std::iter::from_fn(move || {
        let mut case = vec![lines.next()?];
        while let Some(line) = lines.next_if(|l| !starts(l)) {
            case.push(line);
        }
        Some(case)
    })
}

fn replay_lexer(input: &[u8], chunks: &str) -> Vec<String> {
    let mut lexer = Lexer::new(1000);
    let mut out = Vec::new();
    let mut at = 0;
    for n in chunks.split(',').filter(|n| !n.is_empty()) {
        let n: usize = n.parse().unwrap();
        let ground = lexer.feed(&input[at..at + n], |t| out.push(token_line(&t)));
        at += n;
        out.push(format!("g {}", flag(ground)));
    }
    lexer.flush_partial(|t| out.push(token_line(&t)));
    out.push(format!("o {}", lexer.offset()));
    out
}

#[test]
fn lexer_and_classifiers_say_what_the_node_ones_said() {
    for case in cases(LEXER, |l| l.starts_with("case ")) {
        let mut head = case[0].split(' ').skip(1);
        let input = unhex(head.next().unwrap());
        let actual = replay_lexer(&input, head.next().unwrap_or(""));
        assert_eq!(actual, case[1..], "{}", case[0]);
    }
}

#[test]
fn modes_say_what_the_node_ones_said() {
    const MODE_NUMBERS: [u32; 30] = [
        1, 6, 7, 9, 12, 25, 45, 47, 66, 67, 1000, 1002, 1003, 1004, 1005, 1006, 1015, 1016, 1047, 1048, 1049, 2004,
        2026, 3, 5, 69, 1001, 1007, 2031, 9999,
    ];
    for line in MODES.lines() {
        let mut fields = line.split(' ');
        let input = unhex(fields.next().unwrap());
        let mut modes = ModeState::new();
        let mut lexer = Lexer::new(0);
        lexer.feed(&input, |t| modes.apply(&t));
        let state: String = MODE_NUMBERS.iter().map(|&m| modes.state(m).to_string()).collect();
        let raw: String = MODE_NUMBERS.iter().map(|&m| modes.raw(m).to_string()).collect();
        let actual = [state, raw, or_dash(modes.cursor_style()), flag(modes.keypad()).to_string()].join(" ");
        assert_eq!(actual, fields.collect::<Vec<_>>().join(" "), "{line}");
    }
}

#[test]
fn marks_say_what_the_node_ones_said() {
    for line in MARKS.lines() {
        let (input, expected) = line.split_once(' ').unwrap();
        let actual = parse_mark(&unhex(input), "tok").map_or("null".to_owned(), |r| {
            let m = r.mark;
            let kind = match m.kind {
                MarkKind::A => "A",
                MarkKind::B => "B",
                MarkKind::C => "C",
                MarkKind::D => "D",
                MarkKind::N => "N",
            };
            let (command, cwd) = (m.command.as_deref().map(str::as_bytes), m.cwd.as_deref().map(str::as_bytes));
            format!(
                "{kind} {} {} {} {} {} {}",
                or_dash(m.exit),
                text(command),
                text(cwd),
                flag(m.typed),
                flag(m.vi),
                hex(&r.standard)
            )
        });
        assert_eq!(actual, expected, "{line}");
    }
}

fn key_line(ev: &KeyEvent) -> String {
    let name = ev.name.as_deref().map(str::as_bytes);
    format!(
        "{} {} {} {} {} {} {} {}",
        text(name),
        flag(ev.ctrl),
        flag(ev.meta),
        flag(ev.shift),
        flag(ev.option),
        flag(ev.super_key),
        hex(ev.sequence.as_bytes()),
        classify(ev).as_str()
    )
}

fn surrogate(high: Option<u16>) -> String {
    high.map_or("-".to_owned(), |unit| format!("{unit:x}"))
}

/// Node's input is a string of UTF-16 units, written down as UTF-8, where a lone surrogate became U+FFFD: so is it here.
fn utf8(hex: &str) -> String {
    String::from_utf8(unhex(hex)).unwrap()
}

#[test]
fn keys_say_what_the_node_ones_said() {
    let mut last = String::new();
    let mut state = KeyState::default();
    for line in KEYS.lines() {
        match line.split_at(1).0 {
            "k" => {
                let (seq, expected) = line[2..].split_once(' ').unwrap();
                last = utf8(seq);
                assert_eq!(key_line(&decode_key(&last)), expected, "{line}");
            }
            "w" => {
                let (sequences, high) = line[2..].split_once(' ').unwrap();
                let w = decode_win32(&last, None).unwrap();
                assert_eq!(
                    w.sequences,
                    sequences.split(',').filter(|s| *s != ".").map(utf8).collect::<Vec<_>>(),
                    "{line}"
                );
                assert_eq!(surrogate(w.high_surrogate), high, "{line}");
            }
            "i" => {
                let mut fields = line[2..].splitn(3, ' ');
                let seq = utf8(fields.next().unwrap());
                let high = fields.next().unwrap();
                let events: Vec<String> = decode_input_token(&seq, &mut state).iter().map(key_line).collect();
                assert_eq!(surrogate(state.high_surrogate), high, "{line}");
                let events = if events.is_empty() { ".".to_owned() } else { events.join(" | ") };
                assert_eq!(events, fields.next().unwrap(), "{line}");
            }
            _ => state = KeyState::default(),
        }
    }
}

fn input_kind(kind: InputKind) -> &'static str {
    match kind {
        InputKind::Seq => "seq",
        InputKind::PasteStart => "paste-start",
        InputKind::PasteData => "paste-data",
        InputKind::PasteEnd => "paste-end",
        InputKind::LoneEsc => "lone-esc",
    }
}

fn input_line(t: &InputToken<'_>) -> String {
    format!("t {} {} {}", input_kind(t.kind), hex(t.bytes), hex(Cow::as_ref(&t.seq()).as_bytes()))
}

#[test]
fn input_tokens_say_what_the_node_ones_said() {
    let mut tok = InputTokenizer::default();
    let mut now = 0;
    let mut actual = Vec::new();
    let mut expected = Vec::new();
    for line in INPUT.lines() {
        let (op, arg) = line.split_once(' ').unwrap_or((line, ""));
        match op {
            "case" => (tok, now) = (InputTokenizer::default(), 0),
            "feed" => tok.feed(&unhex(arg), now, |t| actual.push(input_line(&t))),
            "tick" => {
                now += arg.parse::<u64>().unwrap();
                tok.on_timer(now, |t| actual.push(input_line(&t)));
            }
            "close" => tok.close(|t| actual.push(input_line(&t))),
            "held" => {
                assert_eq!(hex(tok.held()), arg, "{line}");
                assert_eq!(actual, expected, "{line}");
                actual.clear();
                expected.clear();
            }
            _ => expected.push(line.to_owned()),
        }
    }
}
