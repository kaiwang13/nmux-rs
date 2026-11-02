//! Replays what `@xterm/headless` did: `data/generate.js` ran it on these inputs and wrote down the state after every
//! step. Nothing here is expected by hand, so a difference is a difference from xterm.
//!
//! Every case is replayed twice: with each step's bytes given to the lexer at once, and in pieces of random sizes, which
//! split tokens differently and must change nothing.

use std::fmt::Write;
use std::fs;
use std::path::Path;

use nmux_term::cells::serialize_row;
use nmux_term::{BufferView, CursorShape, LineBuf, MouseEncoding, MouseProtocol, Terminal};
use nmux_vt::Lexer;

const GOLDEN: &str = include_str!("data/terminal.golden");

fn unhex(s: &str) -> Vec<u8> {
    if s == "." {
        return Vec::new();
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// `esc` of generate.js.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if (c as u32) < 0x20 || c == '\x7f' || c == '\\' {
            write!(out, "\\x{:02x}", c as u32).unwrap();
        } else {
            out.push(c);
        }
    }
    out
}

fn widths(line: &LineBuf) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut last: Option<String> = None;
    let mut n = 0;
    let flush = |last: &Option<String>, n: usize, parts: &mut Vec<String>| {
        if let Some(t) = last {
            parts.push(if n > 1 { format!("{t}*{n}") } else { t.clone() });
        }
    };
    for x in 0..line.len() {
        let c = line.cell(x);
        let token = if c.width() == 0 && c.content & 0x3f_ffff != 0 {
            format!("z{:x}", c.content & 0x3f_ffff)
        } else {
            c.width().to_string()
        };
        if last.as_deref() == Some(token.as_str()) {
            n += 1;
        } else {
            flush(&last, n, &mut parts);
            last = Some(token);
            n = 1;
        }
    }
    flush(&last, n, &mut parts);
    if parts.is_empty() { "-".to_owned() } else { parts.join(",") }
}

fn bit(b: bool) -> char {
    if b { '1' } else { '0' }
}

fn dump_buffer(name: &str, b: &BufferView<'_>, out: &mut Vec<String>) {
    let (top, bottom) = b.scroll_region();
    let (sx, sy) = b.saved_cursor();
    out.push(format!(
        "buffer {name} {} {} {} {} {top} {bottom} {sx} {sy}",
        b.len(),
        b.base_y(),
        b.cursor_x(),
        b.cursor_y()
    ));
    let mut line = LineBuf::new();
    for y in 0..b.len() {
        assert!(b.read_line(y, &mut line));
        let mut row = String::new();
        serialize_row(&line, None, &mut row);
        out.push(format!(
            "{}{} {} {}",
            if line.is_wrapped() { '+' } else { '.' },
            line.len(),
            widths(&line),
            esc(&row)
        ));
    }
}

fn dump(term: &Terminal) -> Vec<String> {
    let mut out = Vec::new();
    let m = term.modes();
    out.push(format!(
        "size {} {} {}",
        term.cols(),
        term.rows(),
        if term.alternate_active() { "alternate" } else { "normal" }
    ));
    let flags: String = [
        m.insert,
        m.convert_eol,
        m.application_cursor_keys,
        m.origin,
        m.wraparound,
        m.cursor_blink_option,
        m.reverse_wraparound,
        m.application_keypad,
        m.send_focus,
        m.bracketed_paste,
        m.synchronized_output,
        m.cursor_hidden,
    ]
    .into_iter()
    .map(bit)
    .collect();
    let protocol = match m.mouse_protocol {
        MouseProtocol::None => "NONE",
        MouseProtocol::X10 => "X10",
        MouseProtocol::Vt200 => "VT200",
        MouseProtocol::Drag => "DRAG",
        MouseProtocol::Any => "ANY",
    };
    let encoding = match m.mouse_encoding {
        MouseEncoding::Default => "DEFAULT",
        MouseEncoding::Sgr => "SGR",
        MouseEncoding::SgrPixels => "SGR_PIXELS",
    };
    let style = match m.cursor_style {
        None => "-",
        Some(CursorShape::Block) => "block",
        Some(CursorShape::Underline) => "underline",
        Some(CursorShape::Bar) => "bar",
    };
    let blink = m.cursor_blink.map_or('-', bit);
    out.push(format!("modes {flags} {protocol} {encoding} {style} {blink}"));
    out.push(format!("trimmed {}", term.trimmed()));
    dump_buffer("normal", &term.normal(), &mut out);
    dump_buffer("alternate", &term.alternate(), &mut out);
    out
}

fn hash(lines: &[String]) -> String {
    let text = lines.join("\n");
    let mut a: u32 = 0x811c_9dc5;
    let mut b: u32 = 0x0100_0193 ^ 0x5bd1_e995;
    for &x in text.as_bytes() {
        a = (a ^ u32::from(x)).wrapping_mul(0x0100_0193);
        b = (b ^ u32::from(x)).wrapping_mul(0x0100_0193);
    }
    format!("{a:08x}{b:08x}")
}

enum Step {
    Bytes(Vec<u8>),
    Resize(usize, usize),
    Flush,
}

struct Case {
    name: String,
    cols: usize,
    rows: usize,
    scrollback: usize,
    steps: Vec<(Step, String)>,
    state: Vec<String>,
}

fn cases() -> Vec<Case> {
    let captures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/captures");
    let mut out = Vec::new();
    let mut lines = GOLDEN.lines();
    while let Some(line) = lines.next() {
        let f: Vec<&str> = line.split(' ').collect();
        assert_eq!(f[0], "case", "{line}");
        let mut c = Case {
            name: f[1].to_owned(),
            cols: f[2].parse().unwrap(),
            rows: f[3].parse().unwrap(),
            scrollback: f[4].parse().unwrap(),
            steps: Vec::new(),
            state: Vec::new(),
        };
        let mut step = None;
        for line in lines.by_ref() {
            if line == "end" {
                break;
            }
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            match kind {
                "b" => step = Some(Step::Bytes(unhex(rest))),
                "c" => {
                    let f: Vec<&str> = rest.split(' ').collect();
                    let data = fs::read(captures.join(f[0])).unwrap();
                    step = Some(Step::Bytes(
                        data[f[1].parse::<usize>().unwrap()..f[2].parse::<usize>().unwrap()].to_vec(),
                    ));
                }
                "x" => {
                    let (unit, count) = rest.split_once(' ').unwrap();
                    step = Some(Step::Bytes(unhex(unit).repeat(count.parse().unwrap())));
                }
                "r" => {
                    let (c, r) = rest.split_once(' ').unwrap();
                    step = Some(Step::Resize(c.parse().unwrap(), r.parse().unwrap()));
                }
                "f" => step = Some(Step::Flush),
                "h" => c.steps.push((step.take().unwrap(), rest.to_owned())),
                "s" => c.state.push(rest.to_owned()),
                _ => panic!("unknown line {line}"),
            }
        }
        out.push(c);
    }
    out
}

/// A seeded stream of piece sizes.
struct Pieces(u64);

impl Pieces {
    fn next(&mut self, max: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        1 + usize::try_from(self.0 % max as u64).unwrap_or(0)
    }
}

/// Replays a case, and returns where it first differs, if it does.
fn replay(c: &Case, pieces: Option<&mut Pieces>) -> Option<String> {
    let mut term = Terminal::new(c.cols, c.rows, c.scrollback);
    let mut lexer = Lexer::new(0);
    let mut pieces = pieces;
    for (i, (step, expected)) in c.steps.iter().enumerate() {
        match step {
            Step::Bytes(bytes) => match pieces.as_deref_mut() {
                None => {
                    lexer.feed(bytes, |t| term.advance(&t));
                }
                Some(p) => {
                    let mut at = 0;
                    while at < bytes.len() {
                        let n = p.next(17).min(bytes.len() - at);
                        lexer.feed(&bytes[at..at + n], |t| term.advance(&t));
                        at += n;
                    }
                }
            },
            Step::Resize(cols, rows) => term.resize(*cols, *rows),
            Step::Flush => lexer.flush_partial(|t| term.advance(&t)),
        }
        // Steps end between tokens, but the last can end inside a sequence. xterm has acted on what it can of it, as on a C1
        // control inside a string, and the emulator sees it when the lexer lets go of it, as the pipeline makes it do
        // when output stops: so it does here. xterm had each step in a write of its own.
        lexer.flush_partial(|t| term.advance(&t));
        term.end_write();
        let state = dump(&term);
        if hash(&state) != *expected {
            return Some(format!("{}: differs after step {i}; now:\n{}", c.name, state.join("\n")));
        }
    }
    let state = dump(&term);
    if state != c.state {
        let mut diff = String::new();
        for (k, (a, b)) in state.iter().zip(&c.state).enumerate() {
            if a != b {
                writeln!(diff, "line {k}\n  rust:  {a}\n  xterm: {b}").unwrap();
            }
        }
        return Some(format!("{}: final state differs ({} lines vs {})\n{diff}", c.name, state.len(), c.state.len()));
    }
    None
}

#[test]
fn the_same_as_xterm() {
    let cases = cases();
    assert!(cases.len() > 100);
    let mut failures = Vec::new();
    let only = std::env::var("NMUX_CASE").ok();
    for c in &cases {
        if only.as_deref().is_some_and(|o| o != c.name) {
            continue;
        }
        if std::env::var_os("NMUX_VERBOSE").is_some() {
            eprintln!("case {}", c.name);
        }
        if let Some(f) = replay(c, None) {
            failures.push(f);
        }
    }
    let shown: Vec<&String> = failures.iter().take(5).collect();
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        cases.len(),
        shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n\n")
    );
}

#[test]
fn the_same_in_pieces() {
    let mut pieces = Pieces(0x9e37_79b9_7f4a_7c15);
    let cases = cases();
    let mut failures = Vec::new();
    for c in &cases {
        if let Some(f) = replay(c, Some(&mut pieces)) {
            failures.push(f);
        }
    }
    let names: Vec<&str> = failures.iter().map(|f| f.split(':').next().unwrap_or("")).collect();
    assert!(
        failures.is_empty(),
        "{} cases differ when fed in pieces: {names:?}\n{}",
        failures.len(),
        failures.first().map_or("", |s| s.as_str())
    );
}
