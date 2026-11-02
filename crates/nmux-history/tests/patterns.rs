//! Replays what V8 made of patterns, as `nmux search` and `nmux wait --text` compile them, and what they find in a set of
//! texts: `data/patterns.js` wrote it, with V8's own `RegExp`.

use nmux_history::read::Pattern;
use serde::Deserialize;

#[derive(Deserialize)]
struct Texts {
    texts: Vec<String>,
}

#[derive(Deserialize)]
struct Case {
    p: String,
    f: String,
    e: Option<String>,
    #[serde(default)]
    t: Vec<(usize, Option<String>)>,
}

/// Where this compiled pattern and V8 differ, each said in a line.
fn differences(case: &Case, texts: &[String]) -> Vec<String> {
    let at = format!("/{}/{}", case.p, case.f);
    let compiled = Pattern::new(&case.p, case.f.contains('i'), case.f.contains('m'));
    let re = match (&case.e, compiled) {
        (Some(e), Err(got)) if got == *e => return Vec::new(),
        (Some(e), Err(got)) => return vec![format!("{at}: refused with {got:?}, where V8 says {e:?}")],
        (Some(e), Ok(_)) => return vec![format!("{at}: taken, where V8 says {e:?}")],
        (None, Err(got)) => return vec![format!("{at}: refused with {got:?}, where V8 takes it")],
        (None, Ok(re)) => re,
    };
    let mut out = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        let expected = case.t.iter().find(|(k, _)| *k == i);
        if re.is_match(text) != expected.is_some() {
            out.push(format!("{at} on {text:?}: matches {}, where V8 says {}", re.is_match(text), expected.is_some()));
        } else if let Some((_, Some(marked))) = expected {
            let got = re.highlight(text, "<", ">");
            if got != *marked {
                out.push(format!("{at} on {text:?}: marked {got:?}, where V8 marks {marked:?}"));
            }
        }
    }
    out
}

/// Patterns known to differ, as `src/read/pattern.rs` says: a group repeated by a quantifier keeps what it captured from
/// one time round to the next, a lookbehind of more than one length with a backreference or `\b` in it is refused, and a
/// repeated group that matches nothing stops there.
const KNOWN: &[&str] = &[r"(?:(a)|b)+\1", r"(?<=\1(a))b", r"(?<=(-|\b))a", r"(?<=(\b-)+)a", "(|b)+"];

/// The differences in a golden file, apart from the known ones, and the known ones that no longer differ.
fn replay(golden: &str) -> (Vec<String>, Vec<&'static str>) {
    let mut lines = golden.lines();
    let texts: Texts = serde_json::from_str(lines.next().unwrap()).unwrap();
    let mut wrong = Vec::new();
    let mut known = Vec::new();
    for line in lines {
        let case: Case = serde_json::from_str(line).unwrap();
        let found = differences(&case, &texts.texts);
        match KNOWN.iter().find(|k| **k == case.p) {
            Some(k) if !found.is_empty() => known.push(*k),
            Some(_) => {}
            None => wrong.extend(found),
        }
    }
    (wrong, KNOWN.iter().filter(|k| !known.contains(k)).copied().collect())
}

#[test]
fn a_pattern_means_what_it_means_to_v8() {
    let (wrong, fixed) = replay(include_str!("data/patterns.golden"));
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(fixed, Vec::<&str>::new(), "these no longer differ: KNOWN and the module's note can lose them");
}

/// A larger set, written with `PATTERNS_COUNT=20000 PATTERNS_SEED=7 PATTERNS_OUT=/tmp/p.golden node tests/data/patterns.js`
/// and replayed with `PATTERNS_GOLDEN=/tmp/p.golden cargo test -p nmux-history --test patterns -- --ignored`.
#[test]
#[ignore = "reads a golden file named by PATTERNS_GOLDEN"]
fn a_larger_set_of_patterns_means_what_it_means_to_v8() {
    let path = std::env::var("PATTERNS_GOLDEN").expect("PATTERNS_GOLDEN names a golden file");
    let (wrong, _) = replay(&std::fs::read_to_string(path).unwrap());
    assert!(wrong.is_empty(), "{} differences:\n{}", wrong.len(), wrong.join("\n"));
}
