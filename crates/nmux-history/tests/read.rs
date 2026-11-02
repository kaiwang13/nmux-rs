//! `test/unit/history-read.test.js`, with the files written here rather than by a spool, and what `nmux search` and `nmux view`
//! make of the lines.

use std::fs;
use std::path::{Path, PathBuf};

use nmux_history::read::{
    Kept, Line, Pages, Pattern, Target, Unwritten, Window, all_lines_of, kept_under, lines_of, match_json, match_text,
    matches, pager_args, plain_page, printable, target_line,
};
use nmux_time::Zone;

/// A directory that goes when the test does.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nmux-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn all(dir: &Path, ansi: bool) -> Vec<Line> {
    lines_of(dir, ansi).map(Result::unwrap).collect()
}

const T: i64 = 1_793_534_400_000; // 2026-11-01 12:00 UTC

#[test]
fn lines_come_back_whole_with_their_rows_and_the_time_they_were_written() {
    let root = Dir::new("whole");
    let dir = root.0.join("a1");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("meta.json"),
        r#"{"schema":"nmux.history/1","id":"a1","name":"api","createdAt":"2026-11-01T12:00:00.000Z"}"#,
    )
    .unwrap();
    let five = T + 5000;
    fs::write(
        dir.join("spool-0"),
        format!("@{T}\n.one\n.two\n+-wrapped\n=1:30:3\n@{five}\n.\x1b[0;31mred\x1b[0m\n=1:52:4\n"),
    )
    .unwrap();
    let lines = all(&dir, false);
    let got: Vec<_> = lines.iter().map(|l| (l.row, l.text.as_str(), l.at)).collect();
    assert_eq!(got, [(0, "one", T), (1, "two-wrapped", T), (3, "red", five)]);
    assert_eq!(all(&dir, true)[2].text, "\x1b[0;31mred\x1b[0m");
    let kept: Vec<_> = kept_under(&root.0).into_iter().map(|k| (k.id, k.name)).collect();
    assert_eq!(kept, [("a1".to_owned(), "api".to_owned())]);
}

#[test]
fn a_line_goes_on_across_files_and_a_half_written_last_line_is_not_a_line_yet() {
    let root = Dir::new("files");
    fs::write(root.0.join("spool-0"), format!("@{T}\n.a\n.b-\n")).unwrap();
    fs::write(root.0.join("spool-2"), "+continued\n.c\n.not finished").unwrap();
    fs::write(root.0.join("spool-"), ".not a file of rows\n").unwrap();
    let got: Vec<_> = all(&root.0, false).into_iter().map(|l| (l.row, l.text)).collect();
    assert_eq!(got, [(0, "a".to_owned()), (1, "b-continued".to_owned()), (3, "c".to_owned())]);
}

#[test]
fn rows_that_never_reached_the_disk_are_counted_so_the_numbers_after_them_still_hold() {
    let root = Dir::new("lost");
    fs::write(root.0.join("spool-0"), "@1\n.a\n!5\n.b\n=1:1:7\n").unwrap();
    let got: Vec<_> = all(&root.0, false).into_iter().map(|l| (l.row, l.text, l.lost)).collect();
    assert_eq!(
        got,
        [(0, "a".to_owned(), None), (1, String::new(), Some(5)), (6, "b".to_owned(), None)],
        "and they are a gap of their own"
    );
}

#[test]
fn gaps_in_a_line_come_back_as_spaces_in_colour_and_in_plain_text() {
    let root = Dir::new("gaps");
    fs::write(root.0.join("spool-0"), "@1\n.\x1b[0;31mcol1\x1b[4Ccol2\x1b[0m\n=1:1:1\n").unwrap();
    assert_eq!(all(&root.0, true).into_iter().map(|l| l.text).collect::<Vec<_>>(), ["\x1b[0;31mcol1    col2\x1b[0m"]);
    assert_eq!(all(&root.0, false).into_iter().map(|l| l.text).collect::<Vec<_>>(), ["col1    col2"]);
}

#[test]
fn sessions_are_oldest_first_and_one_without_a_meta_is_not_one() {
    let root = Dir::new("kept");
    for (id, meta) in [
        ("b2", r#"{"id":"b2","name":"newer","createdAt":"2026-11-02T00:00:00.000Z","cwd":"/w"}"#),
        ("a1", r#"{"id":"a1","createdAt":"2026-11-01T00:00:00.000Z"}"#),
        ("c3", "not json"),
    ] {
        fs::create_dir(root.0.join(id)).unwrap();
        fs::write(root.0.join(id).join("meta.json"), meta).unwrap();
    }
    let kept = kept_under(&root.0);
    let got: Vec<_> = kept.iter().map(|k| (k.id.as_str(), k.name.as_str(), k.cwd.as_deref())).collect();
    assert_eq!(got, [("a1", "a1", None), ("b2", "newer", Some("/w"))], "a session with no name goes by its id");
    assert_eq!(kept_under(&root.0.join("nowhere")), Vec::<Kept>::new());
}

fn kept(dir: &Path) -> Kept {
    Kept { id: "abc".to_owned(), name: "s".to_owned(), dir: dir.to_owned(), created_at: None, cwd: None }
}

#[test]
fn what_a_running_session_has_not_written_follows_what_it_has_never_twice() {
    let root = Dir::new("live");
    fs::write(root.0.join("spool-0"), format!("@{T}\n.zero\n.one\n.two\n")).unwrap();
    let live =
        Unwritten::parse(b"1\t1793534401000\ttwo\n2\t0\tthree\x1b[2Cwrapped\n1\t5\tfour\nextra\n", 2, 3, true, 42);
    assert_eq!(live.first, 2);
    let got: Vec<_> = all_lines_of(&kept(&root.0), Some(live), true)
        .map(|l| l.map(|l| (l.row, l.at, l.text)))
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        got,
        [
            (0, T, "zero".to_owned()),
            (1, T, "one".to_owned()),
            (2, T + 1000, "two".to_owned()),
            (3, 42, "three  wrapped".to_owned()),
            (5, 5, "four".to_owned())
        ],
        "a line with no time of its own has now's, and one of two rows counts two"
    );
}

#[test]
fn a_search_finds_lines_in_its_window_and_never_a_lost_one() {
    let line = |at: i64, text: &str, lost: Option<u64>| Line { row: 0, at, text: text.to_owned(), lost };
    let re = Pattern::new("disk", false, false).unwrap();
    let all_time = Window { since: None, until: None };
    assert!(matches(&line(5, "disk full", None), &re, all_time));
    assert!(!matches(&line(5, "disk full", Some(3)), &re, all_time));
    assert!(!matches(&line(5, "disk full", None), &re, Window { since: Some(6), until: None }));
    assert!(matches(&line(5, "disk full", None), &re, Window { since: Some(5), until: Some(5) }));
    assert!(!matches(&line(5, "disk full", None), &re, Window { since: None, until: Some(4) }));
}

#[test]
fn a_match_is_printed_harmless_and_stands_out_on_a_terminal() {
    let k = kept(Path::new("/nowhere"));
    let l = Line { row: 12, at: T, text: "ERROR: \x1b]52;c;aGk=\x07disk full\u{9b}".to_owned(), lost: None };
    let utc = Zone::utc();
    let re = Pattern::new("disk", false, false).unwrap();
    assert_eq!(match_text(&k, &l, &utc, &re, false), "s  2026-11-01 12:00:00  #12  ERROR: ?]52;c;aGk=?disk full?");
    assert_eq!(
        match_text(&k, &l, &utc, &re, true),
        "\x1b[2ms  2026-11-01 12:00:00  #12\x1b[0m  ERROR: ?]52;c;aGk=?\x1b[7mdisk\x1b[27m full?"
    );
    assert_eq!(
        match_json(&k, &l),
        r#"{"session":"abc","name":"s","row":12,"at":"2026-11-01T12:00:00.000Z","text":"ERROR: \u001b]52;c;aGk=\u0007disk full"#.to_owned() + "\u{9b}\"}"
    );
    assert_eq!(printable("ok text"), "ok text");
}

#[test]
fn each_day_starts_with_a_line_saying_which_and_lost_rows_are_said_to_be() {
    let zone = Zone::named("America/Los_Angeles").unwrap();
    let mut pages = Pages::new(&zone, "api", true);
    let day = 86_400_000;
    let lines = [
        Line { row: 0, at: T, text: "one".to_owned(), lost: None },
        Line { row: 1, at: T + 1000, text: String::new(), lost: Some(1) },
        Line { row: 2, at: T + day, text: "two".to_owned(), lost: None },
        Line { row: 3, at: T + day, text: String::new(), lost: Some(7) },
    ];
    let got: Vec<_> = lines.into_iter().map(|l| pages.page(l)).map(|p| (p.head, p.body)).collect();
    let head = |words: &str| format!("\x1b[2m── {words} · America/Los_Angeles · api ──\x1b[0m\n");
    assert_eq!(
        got,
        [
            (head("Sunday 1 November 2026"), "\x1b[2m04:00:00\x1b[0m one\x1b[0m\n".to_owned()),
            (String::new(), "\x1b[2m── 1 row was not kept: the disk did not keep up ──\x1b[0m\n".to_owned()),
            (head("Monday 2 November 2026"), "\x1b[2m04:00:00\x1b[0m two\x1b[0m\n".to_owned()),
            (String::new(), "\x1b[2m── 7 rows were not kept: the disk did not keep up ──\x1b[0m\n".to_owned()),
        ]
    );
    let mut plain = Pages::new(&zone, "api", false);
    let p = plain.page(Line { row: 0, at: T, text: "\x1b[31mred\x1b[0m".to_owned(), lost: None });
    assert_eq!(p.body, "\x1b[31mred\x1b[0m\x1b[0m\n");
    assert_eq!(plain_page(&p), "── Sunday 1 November 2026 · America/Los_Angeles · api ──\nred\n");
}

#[test]
fn a_pager_opens_under_the_day_of_the_line_it_opens_on() {
    let zone = Zone::utc();
    let day = 86_400_000;
    let lines = || {
        let mut pages = Pages::new(&zone, "s", false);
        [(0, T), (1, T + 1), (2, T + day), (3, T + day + 1)]
            .map(|(row, at)| Line { row, at, text: row.to_string(), lost: None })
            .into_iter()
            .map(move |l| Ok(pages.page(l)))
            .collect::<Vec<_>>()
            .into_iter()
    };
    let open = |target| target_line(lines(), target).unwrap();
    assert_eq!(open(Target::default()), None);
    assert_eq!(open(Target { at: Some(0), row: None }), Some(1), "the first line, under its day's");
    assert_eq!(open(Target { at: None, row: Some(1) }), Some(3));
    assert_eq!(open(Target { at: Some(T + day), row: None }), Some(4), "the day's line, with the line under it");
    assert_eq!(open(Target { at: None, row: Some(3) }), Some(6));
    assert_eq!(open(Target { at: None, row: Some(99) }), None);
    assert_eq!(pager_args(None, None), ["+G"]);
    assert_eq!(pager_args(None, Some(4)), ["+4g"]);
    assert_eq!(pager_args(Some("^42"), Some(4)), ["-p", "^42"]);
}

#[test]
fn a_pattern_means_what_it_means_to_javascript() {
    let yes = |source: &str, text: &str| Pattern::new(source, false, false).unwrap().is_match(text);
    assert!(yes(r"^\d+$", "2026"));
    assert!(!yes(r"^\d+$", "٣"), "\\d is ASCII digits");
    assert!(!yes(r"^\w$", "é"), "\\w is ASCII word characters");
    assert!(yes(r"^\s$", "\u{feff}"));
    assert!(yes(r"a\bb|x\b", "x é"), "\\b is between ASCII word characters and the rest");
    assert!(!yes("a.b", "a\rb"));
    assert!(yes("a.b", "a\u{85}b"));
    assert!(yes("a{", "a{"), "a brace that quantifies nothing is a brace");
    assert!(yes("x{2}", "xx") && !yes("^x{2}$", "x"));
    assert!(yes("}]", "}]"));
    assert!(yes(r"[^]", "\n") && !yes("[]", "anything"));
    assert!(yes(r"[\d-]+$", "12-3"));
    assert!(yes(r"[\W]", "-") && !yes(r"^[\W]$", "a"));
    assert!(yes(r"foo(?=bar)", "foobar") && !yes(r"foo(?!bar)", "foobar"), "lookahead");
    assert!(yes(r"(?<=\$)\d", "$5") && !yes(r"(?<!\$)\d", "$5"), "lookbehind");
    assert!(yes(r"(a)\1", "aa") && !yes(r"^(a)\1$", "ab"), "backreferences");
    assert!(yes(r"(?<x>q)\k<x>", "qq"));
    assert!(yes(r"\x41B\/\-", "AB/-"));
    assert!(yes(r"😀", "😀"));
    assert!(yes(r"\cA", "\u{1}"));
    assert!(Pattern::new("needle-\\w+$", true, false).unwrap().is_match("Needle-one"));
    assert!(Pattern::new("^b$", false, true).unwrap().is_match("a\nb\nc"));
    assert!(!yes("^b$", "a\nb\nc"));
    for bad in ["(", "[a", "a\\", "*"] {
        let e = Pattern::new(bad, false, false).unwrap_err();
        assert!(e.starts_with(&format!("Invalid regular expression: /{bad}/: ")), "{e}");
    }
    let re = Pattern::new("o", false, false).unwrap();
    assert_eq!(re.highlight("foo bar", "<", ">"), "f<o><o> bar");
}
