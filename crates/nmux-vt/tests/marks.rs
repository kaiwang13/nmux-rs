//! `test/unit/marks.test.js`. The last test there is of `sameCommand`, which lives with the server.

use nmux_vt::marks::{Mark, MarkKind, ParsedMark, parse_mark};

const TOKEN: &str = "abc123";

fn marked(data: &str) -> Option<ParsedMark> {
    parse_mark(data.as_bytes(), TOKEN)
}

fn with_token(data: &str) -> String {
    format!("{data};nmux={TOKEN}")
}

fn mark(data: &str) -> Mark {
    marked(&with_token(data)).unwrap().mark
}

#[test]
fn a_mark_needs_the_token() {
    assert!(marked("133;D;0").is_none());
    assert!(marked("133;D;0;nmux=wrong").is_none());
    assert!(marked("133;A;click_events=1").is_none());
    assert!(marked(&with_token("133;D;0")).is_some());
}

#[test]
fn only_the_four_marks_count() {
    assert!(marked(&with_token("133;P")).is_none());
    assert_eq!(mark("133;N").kind, MarkKind::N);
    assert!(marked(&with_token("133;N")).unwrap().standard.is_empty(), "it means nothing to a terminal");
    assert!(marked(&format!("133;nmux={TOKEN}")).is_none());
}

#[test]
fn a_command_and_a_directory_come_back_as_they_were() {
    assert_eq!(mark("133;C;cmdline_url=echo%20%22a%3Bb%25c%22").command.as_deref(), Some("echo \"a;b%c\""));
    let d = mark("133;D;130;cwd=/tmp/a%3Bb");
    assert_eq!(d.exit, Some(130));
    assert_eq!(d.cwd.as_deref(), Some("/tmp/a;b"));
}

#[test]
fn bad_encoding_is_shown_as_it_came_rather_than_refused() {
    assert_eq!(mark("133;C;cmdline_url=100%").command.as_deref(), Some("100%"));
}

#[test]
fn a_terminal_gets_the_standard_mark_and_neither_the_token_nor_the_directory() {
    let standard = |data: &str| marked(&with_token(data)).unwrap().standard;
    assert_eq!(standard("133;A;redraw=0"), b"\x1b]133;A;redraw=0\x07");
    assert_eq!(standard("133;B"), b"\x1b]133;B\x07");
    assert_eq!(standard("133;C;cmdline_url=ls"), b"\x1b]133;C;cmdline_url=ls\x07");
    assert_eq!(standard("133;D;2;cwd=/x"), b"\x1b]133;D;2\x07");
}
