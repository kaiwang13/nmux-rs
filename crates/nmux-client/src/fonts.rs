//! Whether a terminal shows a Nerd Font's icons, which no terminal can be asked. What can be is its name and the size of its
//! text in pixels, and so the shape of a character's cell, which is its font's: that tells a terminal whose user has seen the
//! icons in it from the same one without the font, on another machine or since. One that has them built in is known by its
//! name. In any other they are taken to be missing, since boxes in their place are worse than none.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use nmux_platform::{RawMode, readable_within, self_tty, window_size};
use serde_json::{Value, json};

/// Asks a terminal its name (XTVERSION) and the size of its text (XTWINOPS 14).
pub const QUERY: &str = "\x1b[>0q\x1b[14t";
/// Asks whether it is well, which every terminal answers: what it has not said before that it will not say.
const WELL_QUERY: &str = "\x1b[5n";
const WELL: &[u8] = b"\x1b[0n";
const ASK_TIMEOUT: Duration = Duration::from_millis(1500);
/// Those with the icons built in. kitty has had them since 0.36.
const BUILT_IN: [&str; 3] = ["ghostty", "wezterm", "kitty"];
/// How far two shapes of a cell may be apart and still be one font's, in percent: a terminal rounds a cell to whole pixels, each
/// size of the text another way. In VS Code's (xterm.js 6.1, 11 to 18 px, at five scales) Maple Mono's is 0.43 to 0.47 but for
/// the smallest, and 0.45 at 15 px; those of the fonts that are there without it start at 0.487.
const SAME_SHAPE: f64 = 5.0;

/// `overlay.nerdFont`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NerdFont {
    #[default]
    No,
    Yes,
    /// `auto`: in a terminal with them built in, and in those that look like one of these (`overlay.nerdFontIn`).
    Auto(Vec<String>),
}

impl NerdFont {
    /// What the configuration has.
    pub fn from_config(value: Option<&Value>, seen_in: Option<&Value>) -> Self {
        match value {
            Some(Value::String(s)) if s == "auto" => {
                let looks = seen_in.and_then(Value::as_array).into_iter().flatten();
                Self::Auto(looks.filter_map(|l| l.as_str().map(str::to_owned)).collect())
            }
            Some(v) if crate::config::truthy(v) => Self::Yes,
            _ => Self::No,
        }
    }

    /// Whether the terminal has to be asked.
    pub fn asks(&self) -> bool {
        matches!(self, Self::Auto(_))
    }

    /// Whether a terminal of this size that said this shows the icons.
    pub fn shows(&self, told: &Told, cols: u32, rows: u32) -> bool {
        match self {
            Self::No => false,
            Self::Yes => true,
            Self::Auto(seen_in) => {
                told.built_in() || told.looks(cols, rows).is_some_and(|l| seen_in.iter().any(|s| alike(s, &l)))
            }
        }
    }
}

/// Whether two of [`Told::looks`] are one terminal's with one font.
fn alike(a: &str, b: &str) -> bool {
    let parts =
        |s: &str| s.rsplit_once(' ').and_then(|(name, shape)| Some((name.to_owned(), shape.parse::<f64>().ok()?)));
    match (parts(a), parts(b)) {
        (Some((a, x)), Some((b, y))) => a == b && (x - y).abs() * 100.0 <= x.max(y) * SAME_SHAPE,
        _ => false,
    }
}

/// What a terminal said of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Told {
    name: Option<String>,
    /// Its text's width and height in pixels.
    px: Option<(u32, u32)>,
}

impl Told {
    /// Takes what a terminal says of itself out of its input: the rest was typed.
    pub fn take(&mut self, s: &[u8]) -> Vec<u8> {
        let mut rest = Vec::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            if let Some((name, len)) = name_at(&s[i..]) {
                self.name = Some(name);
                i += len;
            } else if let Some((px, len)) = size_at(&s[i..]) {
                self.px = Some(px);
                i += len;
            } else {
                rest.push(s[i]);
                i += 1;
            }
        }
        rest
    }

    /// Whether there is more for it to say.
    pub fn waits(&self) -> bool {
        self.name.is_none() || self.px.is_none()
    }

    /// Its name and version apart: `xterm.js(5.5.0)`, `ghostty 1.2.0`, `WezTerm 20240203-110809-5046fc22`.
    fn named(&self) -> Option<(&str, &str)> {
        let name = self.name.as_deref()?.trim();
        let end = name.find(['(', ' ']).unwrap_or(name.len());
        (end > 0).then(|| (&name[..end], name[end..].trim_matches(['(', ')', ' '])))
    }

    fn built_in(&self) -> bool {
        let Some((name, version)) = self.named() else { return false };
        let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(name)) && (name != "kitty" || version >= (0, 36))
    }

    /// What it looks like, for a terminal of this size: its name, and its cells' width to their height.
    pub fn looks(&self, cols: u32, rows: u32) -> Option<String> {
        let ((name, _), (w, h)) = (self.named()?, self.px?);
        if cols == 0 || rows == 0 || w == 0 || h == 0 {
            return None;
        }
        let shape = (f64::from(w) / f64::from(cols)) / (f64::from(h) / f64::from(rows));
        Some(format!("{name} {shape:.3}"))
    }
}

/// `ESC P > | name ESC \`
fn name_at(s: &[u8]) -> Option<(String, usize)> {
    let rest = s.strip_prefix(b"\x1bP>|")?;
    let len = rest.windows(2).position(|w| w == b"\x1b\\")?;
    let name = String::from_utf8_lossy(&rest[..len]).chars().filter(|c| !c.is_control()).take(100).collect();
    Some((name, 4 + len + 2))
}

/// `CSI 4 ; height ; width t`
fn size_at(s: &[u8]) -> Option<((u32, u32), usize)> {
    let rest = s.strip_prefix(b"\x1b[4;")?;
    let len = rest.iter().position(|b| *b == b't')?;
    let (h, w) = std::str::from_utf8(&rest[..len]).ok()?.split_once(';')?;
    Some(((w.parse().ok()?, h.parse().ok()?), 4 + len + 1))
}

/// `nmux __terminal`: what the terminal this runs in says of itself, as JSON: `looks`, for `overlay.nerdFontIn`, or null where it
/// does not say enough, and whether it has the icons built in. 1 where there is no terminal.
pub fn main() -> i32 {
    let Some((told, cols, rows)) = ask() else {
        eprintln!("nmux: __terminal: no terminal here");
        return 1;
    };
    println!("{}", json!({ "name": told.name, "looks": told.looks(cols, rows), "builtIn": told.built_in() }));
    0
}

fn ask() -> Option<(Told, u32, u32)> {
    let mut tty = OpenOptions::new().read(true).write(true).open(self_tty()?).ok()?;
    let (cols, rows) = window_size(tty.as_fd()).ok()?;
    let raw = RawMode::enter(tty.as_fd()).ok()?;
    let mut said = Vec::new();
    tty.write_all(format!("{QUERY}{WELL_QUERY}").as_bytes()).ok()?;
    let until = Instant::now() + ASK_TIMEOUT;
    let mut buf = [0; 256];
    while !said.windows(WELL.len()).any(|w| w == WELL) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || !readable_within(tty.as_fd(), left) {
            break;
        }
        match tty.read(&mut buf) {
            Ok(n) if n > 0 => said.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    drop(raw);
    let mut told = Told::default();
    told.take(&said);
    Some((told, u32::from(cols), u32::from(rows)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(s: &str) -> Told {
        let mut t = Told::default();
        t.take(s.as_bytes());
        t
    }

    #[test]
    fn what_a_terminal_says_of_itself_is_taken_out_of_what_was_typed() {
        let mut t = Told::default();
        assert_eq!(t.take(b"a\x1bP>|xterm.js(6.1.0)\x1b\\b\x1b[4;280;927tc\x1b[A"), b"abc\x1b[A");
        assert!(!t.waits());
        assert_eq!(t.looks(103, 14).unwrap(), "xterm.js 0.450");
        let mut t = Told::default();
        assert_eq!(t.take(b"\x1b[4;5u\x1bP>|half"), b"\x1b[4;5u\x1bP>|half", "neither is one of these");
        assert!(t.waits() && t.looks(103, 14).is_none());
        assert!(told("\x1b[4;0;0t\x1bP>|x\x1b\\").looks(103, 14).is_none());
        assert!(told("\x1b[4;280;927t\x1bP>|\x1b\\").looks(103, 14).is_none(), "one without a name");
    }

    #[test]
    fn the_icons_are_for_a_terminal_that_has_them_built_in_or_looks_like_one_they_were_seen_in() {
        let auto = NerdFont::Auto(vec!["other 0.450".into(), "xterm.js 0.450".into(), "broken".into()]);
        // Maple Mono at a few sizes, rounded to whole pixels, and then Menlo, which is there without it
        for (px, shows) in
            [("280;927", true), ("266;865", true), ("245;803", true), ("252;930", false), ("238;868", false)]
        {
            let t = told(&format!("\x1bP>|xterm.js(5.6.0)\x1b\\\x1b[4;{px}t"));
            assert_eq!(auto.shows(&t, 103, 14), shows, "{px}: {:?}", t.looks(103, 14));
            assert!(!NerdFont::No.shows(&t, 103, 14) && NerdFont::Yes.shows(&t, 103, 14));
        }
        assert!(!auto.shows(&told("\x1b[4;280;927t"), 103, 14), "it might be any");
        assert!(!auto.shows(&Told::default(), 103, 14));
        for (name, has) in [
            ("ghostty 1.2.0", true),
            ("WezTerm 20240203-110809-5046fc22", true),
            ("kitty(0.36.0)", true),
            ("kitty(0.35.2)", false),
            ("kitty(1.0.0)", true),
            ("iTerm2 3.5.0", false),
            ("ghostty-like", false),
        ] {
            assert_eq!(NerdFont::Auto(vec![]).shows(&told(&format!("\x1bP>|{name}\x1b\\")), 80, 24), has, "{name}");
        }
    }

    #[test]
    fn the_configuration_says_yes_no_or_that_the_terminal_decides() {
        let of = |v: Value| NerdFont::from_config(Some(&v), Some(&json!(["a 0.5", 3])));
        assert_eq!(of(json!("auto")), NerdFont::Auto(vec!["a 0.5".into()]));
        assert_eq!((of(json!(true)), of(json!(false)), of(Value::Null)), (NerdFont::Yes, NerdFont::No, NerdFont::No));
        assert_eq!(NerdFont::from_config(None, None), NerdFont::No);
    }
}
