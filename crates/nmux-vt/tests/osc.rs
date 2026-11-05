//! The colours and progress a program sets with an OSC: what each one does, and what a terminal that attaches is told.

use nmux_vt::osc::{Change, Shown, Slot, changes, scan};

fn all(data: &str) -> Vec<Change<'_>> {
    let mut out = Vec::new();
    changes(data.as_bytes(), |c| out.push(c));
    out
}

#[test]
fn each_osc_says_what_it_sets_and_resets_and_queries_and_strangers_say_nothing() {
    use Change::{Progress, Reset, ResetPalette, Set};
    use Slot::{Background, Cursor, Foreground, Palette};
    assert_eq!(
        all("4;1;#ff0000;255;rgb:0/0/0;256;red;2;?;x;blue"),
        [Set(Palette(1), "#ff0000"), Set(Palette(255), "rgb:0/0/0")]
    );
    assert_eq!(all("10;white;black;?;green"), [Set(Foreground, "white"), Set(Background, "black")], "12 was a query");
    assert_eq!(all("11;dark slate gray"), [Set(Background, "dark slate gray")]);
    assert_eq!(all("12;#00ff00"), [Set(Cursor, "#00ff00")]);
    assert_eq!(all("11;?"), []);
    assert_eq!(all("11;a\u{7f}"), [], "nothing a terminal would read as more than a colour");
    assert_eq!(all(&format!("11;{}", "f".repeat(65))), []);
    assert_eq!(all("104;3;9"), [Reset(Palette(3)), Reset(Palette(9))]);
    assert_eq!(all("104"), [ResetPalette]);
    assert_eq!(all("104;"), [ResetPalette]);
    assert_eq!(all("110"), [Reset(Foreground)]);
    assert_eq!(all("111"), [Reset(Background)]);
    assert_eq!(all("112"), [Reset(Cursor)]);
    assert_eq!(all("9;4;1;50"), [Progress(Some("1;50"))]);
    assert_eq!(all("9;4;3"), [Progress(Some("3"))]);
    assert_eq!(all("9;4;0;0"), [Progress(None)]);
    assert_eq!(all("9;4"), [Progress(None)]);
    assert_eq!(all("9;4;7;1"), []);
    assert_eq!(all("9;4;1;50;x"), []);
    assert_eq!(all("9;hello"), [], "a notification");
    assert_eq!(all("9;40"), []);
    assert_eq!(all("0;title"), []);
}

fn shown(oscs: &[&str]) -> Shown {
    let mut s = Shown::default();
    for o in oscs {
        s.apply(o.as_bytes());
    }
    s
}

#[test]
fn a_terminal_that_attaches_is_told_what_is_set_now_and_a_new_program_takes_the_progress_off() {
    let s = shown(&["4;9;red;1;#010101", "11;#202020", "9;4;1;40", "12;blue", "104;9", "9;4;1;70"]);
    assert_eq!(s.restore(), "\x1b]4;1;#010101\x07\x1b]11;#202020\x07\x1b]12;blue\x07\x1b]9;4;1;70\x07");
    assert_eq!(s.gone(), "\x1b]9;4;0\x07");

    let mut s = shown(&["4;3;red", "10;white", "9;4;3"]);
    s.reset_colors(); // RIS
    assert_eq!(s.restore(), "\x1b]9;4;3\x07", "progress is not a setting");
    let s = shown(&["4;3;red;4;blue", "104", "9;4;1;10", "9;4;0"]);
    assert_eq!((s.restore(), s.gone()), (String::new(), ""));
}

fn scanned(s: &str) -> (Vec<String>, usize) {
    let mut found = Vec::new();
    let rest = scan(s.as_bytes(), |d| found.push(String::from_utf8_lossy(d).into_owned()));
    (found, rest)
}

#[test]
fn oscs_are_found_in_bytes_and_one_not_ended_is_left_for_later() {
    let ended = |s: &str| (s.len(), scanned(s));
    let (n, got) = ended("a\x1b]11;red\x07b\x1b[0m\x1b]4;1;blue\x1b\\c");
    assert_eq!(got, (vec!["11;red".into(), "4;1;blue".into()], n));
    let (n, got) = ended("\x1b]11;red\x1b]10;x\x07");
    assert_eq!(got, (vec!["10;x".into()], n), "one cut short by another");
    let (n, got) = ended("\x1b]11;red\x18\x1b]10;x\x07");
    assert_eq!(got, (vec!["10;x".into()], n), "cancelled");
    let (n, got) = ended("ab\x1b[");
    assert_eq!(got, (vec![], n), "not an OSC");
    for unfinished in ["ab\x1b]11;re", "ab\x1b]11;red\x1b", "ab\x1b"] {
        assert_eq!(scanned(unfinished), (vec![], 2), "{unfinished:?}");
    }
}
