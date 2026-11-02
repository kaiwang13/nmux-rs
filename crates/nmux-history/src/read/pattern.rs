//! A pattern as a person gives one to `nmux search` or `nmux wait --text`: JavaScript's regular expressions, which the Node
//! code compiles with `new RegExp`. They are translated into `fancy-regex`'s syntax, which has the lookaround and the
//! backreferences JavaScript has: `\d`, `\w`, `\s` and `\b` are JavaScript's own, ASCII digits and word characters and its
//! set of spaces, `.` stops at the line ends JavaScript knows, and a `{` or `]` that starts nothing is the character itself.

use std::fmt::Write as _;

use fancy_regex::{Regex, RegexBuilder};

/// What `\s` is in JavaScript, as the inside of a class.
const SPACE: &str = r"\t\n\x0B\x0C\r\x20\xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";
const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";
/// `\b` between ASCII word characters and the rest, which `fancy-regex` can only say with lookaround.
const BOUNDARY: &str = r"(?:(?<=[0-9A-Za-z_])(?![0-9A-Za-z_])|(?<![0-9A-Za-z_])(?=[0-9A-Za-z_]))";
/// `\B`.
const NOT_BOUNDARY: &str = r"(?:(?<=[0-9A-Za-z_])(?=[0-9A-Za-z_])|(?<![0-9A-Za-z_])(?![0-9A-Za-z_]))";

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Pattern {
    re: Regex,
}

impl Pattern {
    /// Compiles `source` as `new RegExp(source, flags)` would, with `i` as `ignore_case` and `m` as `multi_line`. The error is
    /// for a person, after `bad pattern: `.
    pub fn new(source: &str, ignore_case: bool, multi_line: bool) -> Result<Self, String> {
        let flags = format!("{}{}", if ignore_case { "i" } else { "" }, if multi_line { "m" } else { "" });
        let invalid = |why: &str| format!("Invalid regular expression: /{source}/{flags}: {why}");
        let translated = translate(source).map_err(|e| invalid(&e))?;
        let re = RegexBuilder::new(&translated)
            .case_insensitive(ignore_case)
            .multi_line(multi_line)
            .build()
            .map_err(|e| invalid(&e.to_string()))?;
        Ok(Self { re })
    }

    /// Whether it matches somewhere in `text`. A search that gives up, which only a pathological pattern makes it do, is no
    /// match.
    pub fn is_match(&self, text: &str) -> bool {
        self.re.is_match(text).unwrap_or(false)
    }

    /// `text` with every match between `before` and `after`.
    pub fn highlight(&self, text: &str, before: &str, after: &str) -> String {
        let mut out = String::with_capacity(text.len() + 16);
        let mut last = 0;
        for m in self.re.find_iter(text) {
            let Ok(m) = m else { break };
            out.push_str(&text[last..m.start()]);
            out.push_str(before);
            out.push_str(m.as_str());
            out.push_str(after);
            last = m.end();
        }
        out.push_str(&text[last..]);
        out
    }
}

/// A character as a literal in `fancy-regex`'s syntax.
fn literal(out: &mut String, c: char) {
    if c.is_ascii_punctuation() || c == ' ' {
        let _ = write!(out, "\\x{:02X}", u32::from(c));
    } else {
        out.push(c);
    }
}

/// What one escape after a backslash means, as JavaScript reads it without the `u` flag.
enum Escape {
    /// A class: `\d`, `\W`, as the inside of a class, and whether it is negated.
    Class(&'static str, bool),
    /// A word boundary, or not one.
    Boundary(bool),
    /// One character.
    Char(char),
    /// A backreference, by number or by name, as it is written.
    Back(String),
}

/// Reads the escape that starts at `chars[i]`, after the backslash, and says how many characters it took.
fn escape(chars: &[char], i: usize, in_class: bool) -> Result<(Escape, usize), String> {
    let Some(&c) = chars.get(i) else { return Err("\\ at end of pattern".to_owned()) };
    let hex = |from: usize, n: usize| -> Option<u32> {
        let s: String = chars.get(from..from + n)?.iter().collect();
        if s.len() == n && s.chars().all(|c| c.is_ascii_hexdigit()) { u32::from_str_radix(&s, 16).ok() } else { None }
    };
    Ok(match c {
        'd' => (Escape::Class(DIGIT, false), 1),
        'D' => (Escape::Class(DIGIT, true), 1),
        'w' => (Escape::Class(WORD, false), 1),
        'W' => (Escape::Class(WORD, true), 1),
        's' => (Escape::Class(SPACE, false), 1),
        'S' => (Escape::Class(SPACE, true), 1),
        'b' if in_class => (Escape::Char('\u{8}'), 1),
        'b' => (Escape::Boundary(true), 1),
        'B' if !in_class => (Escape::Boundary(false), 1),
        'n' => (Escape::Char('\n'), 1),
        'r' => (Escape::Char('\r'), 1),
        't' => (Escape::Char('\t'), 1),
        'f' => (Escape::Char('\u{c}'), 1),
        'v' => (Escape::Char('\u{b}'), 1),
        '0' if !chars.get(i + 1).is_some_and(char::is_ascii_digit) => (Escape::Char('\0'), 1),
        '1'..='9' if !in_class => {
            let n = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
            (Escape::Back(chars[i..i + n].iter().collect()), n)
        }
        'x' => match hex(i + 1, 2).and_then(char::from_u32) {
            Some(ch) => (Escape::Char(ch), 3),
            None => (Escape::Char('x'), 1),
        },
        'u' => match hex(i + 1, 4) {
            Some(high @ 0xd800..=0xdbff)
                if chars.get(i + 5) == Some(&'\\')
                    && chars.get(i + 6) == Some(&'u')
                    && hex(i + 7, 4).is_some_and(|low| (0xdc00..=0xdfff).contains(&low)) =>
            {
                let low = hex(i + 7, 4).unwrap_or(0xdc00);
                let ch = char::from_u32(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)).unwrap_or('\u{fffd}');
                (Escape::Char(ch), 11)
            }
            Some(unit) => (Escape::Char(char::from_u32(unit).unwrap_or('\u{fffd}')), 5),
            None => (Escape::Char('u'), 1),
        },
        'c' => match chars.get(i + 1) {
            Some(&l) if l.is_ascii_alphabetic() => (Escape::Char(char::from(l as u8 % 32)), 2),
            _ => (Escape::Char('\\'), 0),
        },
        'k' if !in_class && chars.get(i + 1) == Some(&'<') => {
            let n = chars[i..].iter().position(|&c| c == '>').ok_or("Invalid named reference")?;
            (Escape::Back(chars[i..=i + n].iter().collect()), n + 1)
        }
        // Anything else stands for itself.
        c => (Escape::Char(c), 1),
    })
}

/// A JavaScript pattern in `fancy-regex`'s syntax.
fn translate(source: &str) -> Result<String, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len() * 2);
    let mut i = 0;
    let mut in_class = false;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\\' => {
                let (e, used) = escape(&chars, i, in_class)?;
                i += used;
                match e {
                    Escape::Class(set, false) if in_class => out.push_str(set),
                    Escape::Class(set, negated) => {
                        let _ = write!(out, "[{}{set}]", if negated { "^" } else { "" });
                    }
                    Escape::Boundary(yes) => out.push_str(if yes { BOUNDARY } else { NOT_BOUNDARY }),
                    Escape::Char(ch) => literal(&mut out, ch),
                    Escape::Back(name) => {
                        out.push('\\');
                        out.push_str(&name);
                    }
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '[' if in_class => out.push_str(r"\["),
            '&' | '~' | '-' if in_class && chars.get(i) == Some(&c) => {
                literal(&mut out, c);
                literal(&mut out, c);
                i += 1;
            }
            _ if in_class => out.push(c),
            '[' => match (chars.get(i), chars.get(i + 1)) {
                (Some(']'), _) => {
                    out.push_str(r"[^\x00-\x{10FFFF}]");
                    i += 1;
                }
                (Some('^'), Some(']')) => {
                    out.push_str(r"[\x00-\x{10FFFF}]");
                    i += 2;
                }
                (Some('^'), _) => {
                    out.push_str("[^");
                    i += 1;
                    in_class = true;
                }
                _ => {
                    out.push('[');
                    in_class = true;
                }
            },
            '.' => out.push_str(r"[^\n\r\x{2028}\x{2029}]"),
            '{' => match quantifier(&chars[i..]) {
                Some(n) => {
                    out.extend(&chars[i - 1..i + n]);
                    i += n;
                }
                None => literal(&mut out, '{'),
            },
            '}' | ']' => literal(&mut out, c),
            _ => out.push(c),
        }
    }
    if in_class {
        return Err("Unterminated character class".to_owned());
    }
    Ok(out)
}

/// The length of what follows a `{` that makes it a quantifier, `n}`, `n,}` or `n,m}`, if it does.
fn quantifier(rest: &[char]) -> Option<usize> {
    let digits = |from: usize| rest[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let n = digits(0);
    if n == 0 {
        return None;
    }
    match rest.get(n)? {
        '}' => Some(n + 1),
        ',' => {
            let m = digits(n + 1);
            (rest.get(n + 1 + m)? == &'}').then_some(n + m + 2)
        }
        _ => None,
    }
}
