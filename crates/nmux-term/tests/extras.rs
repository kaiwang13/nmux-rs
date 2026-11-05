//! What a cell keeps that xterm does not: the hyperlink it is in and the prompt marks printed just before it, through the
//! history, a reflow and a compaction of the attributes, and how rows are written with them.

use nmux_term::Terminal;
use nmux_term::cells::{Extras, cut_line, logical_lines, serialize_rows};

fn rows(t: &Terminal, from: usize, to: usize, extras: Extras) -> Vec<String> {
    serialize_rows(&t.normal(), from, to, None, extras)
}

const OPEN: &str = "\x1b]8;id=7;http://a.example/x\x1b\\";
const CLOSE: &str = "\x1b]8;;\x1b\\";

#[test]
fn a_link_is_written_as_one_and_only_what_sgr_underlined_is_underlined() {
    let mut t = Terminal::new(30, 3, 100);
    t.write(
        b"a \x1b]8;id=7;http://a.example/x\x07li\x1b[1mnk\x1b]8;;\x07 b \x1b[4m\x1b]8;;http://u\x1b\\u\x1b]8;;\x1b\\",
    );
    let [row] = &rows(&t, 0, 1, Extras::NONE)[..] else { panic!() };
    assert_eq!(row, "a \x1b[0;4mli\x1b[0;1;4mnk\x1b[0;1m b \x1b[0;1;4mu\x1b[0m", "as cells.js writes it");
    let [row] = &rows(&t, 0, 1, Extras::LINKS)[..] else { panic!() };
    assert_eq!(
        row,
        &format!("a {OPEN}li\x1b[0;1mnk{CLOSE} b \x1b]8;;http://u\x1b\\\x1b[0;1;4mu{CLOSE}\x1b[0m"),
        "the link is a link, and only the last is underlined"
    );
    assert_eq!(logical_lines(&t.normal(), 0, 1, true)[0], *row, "text read with colours has it too");
}

#[test]
fn a_link_too_long_to_keep_is_underlined_as_before() {
    let mut t = Terminal::new(10, 3, 100);
    t.write(format!("\x1b]8;;http://{}\x07ab\x1b]8;;\x07", "x".repeat(5000)).as_bytes());
    assert_eq!(rows(&t, 0, 1, Extras::LINKS), ["\x1b[0;4mab\x1b[0m"]);
}

#[test]
fn links_go_through_the_history_a_reflow_and_a_compaction() {
    let mut t = Terminal::new(12, 3, 100);
    for i in 0..6 {
        t.write(format!("\x1b]8;;http://h/{i}\x07link{i}\x1b]8;;\x07 ok\r\n").as_bytes());
    }
    let want = |i: usize| format!("\x1b]8;;http://h/{i}\x1b\\link{i}{CLOSE} ok");
    assert_eq!(rows(&t, 0, 2, Extras::LINKS), [want(0), want(1)], "from the history");
    t.resize(4, 3);
    let n = t.normal().len();
    let all: Vec<String> = logical_lines(&t.normal(), 0, n, true).into_iter().filter(|l| !l.is_empty()).collect();
    assert_eq!(all.len(), 6, "{all:?}");
    assert!(all.iter().enumerate().all(|(i, l)| l.contains(&format!("\x1b]8;;http://h/{i}\x1b\\"))), "{all:?}");
    t.resize(12, 3);
    // thousands of colours make the table of attributes compact, which must keep the link open in the pen
    t.write(b"\x1b]8;;http://kept\x07");
    for c in 0..5000u32 {
        t.write(format!("\x1b[38;2;{};{};{}m\x08", c % 256, c / 256, 1).as_bytes());
    }
    t.write(b"\x1b[mz\x1b]8;;\x07");
    let last = logical_lines(&t.normal(), 0, t.normal().len(), true).into_iter().rfind(|l| !l.is_empty()).unwrap();
    assert_eq!(last, format!("\x1b]8;;http://kept\x1b\\z{CLOSE}"));
}

#[test]
fn marks_wait_for_the_next_character_and_are_written_only_for_a_terminal() {
    let mut t = Terminal::new(20, 4, 100);
    t.write(b"out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07\r\n\x1b]133;D;1\x07\x1b]133;A\x07$ ");
    let all = rows(&t, 0, 4, Extras::ALL);
    assert_eq!(
        all,
        [
            "out".to_owned(),
            "\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07ls".to_owned(),
            String::new(),
            "\x1b]133;C\x07\x1b]133;D;1\x07\x1b]133;A\x07$ ".to_owned(),
        ],
        "a command with no output: its C waits with the next prompt's marks"
    );
    assert_eq!(rows(&t, 0, 4, Extras::LINKS), ["out", "$ ls", "", "$ "]);
    t.write(b"\r\n\x1b]133;A\x07\x1b]133;A\x07\x1b]133;B\x07\x1b]133;A\x07x");
    assert_eq!(rows(&t, 4, 5, Extras::ALL), ["\x1b]133;A\x07x"], "the same twice is once, and an empty input none");
    t.write(b"\r\n\x1b]133;D;0\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;A\x07y");
    assert_eq!(rows(&t, 5, 6, Extras::ALL), ["\x1b]133;D;0\x07\x1b]133;C\x07\x1b]133;A\x07y"]);
    assert_eq!(rows(&t, 0, 4, Extras::NONE), ["out", "$ ls", "", "$ "]);
}

#[test]
fn a_mark_goes_where_its_cell_goes_and_is_gone_with_it() {
    let mut t = Terminal::new(10, 3, 100);
    t.write(b"\x1b]133;A\x07\x1b[2C$ x\r\n\x1b]133;A\x07$ y\x1b[1;1H\x1b[2K");
    for _ in 0..4 {
        t.write(b"\r\n"); // into the history
    }
    let all: Vec<String> = rows(&t, 0, t.normal().len(), Extras::ALL).into_iter().filter(|r| !r.is_empty()).collect();
    assert_eq!(all, ["\x1b]133;A\x07$ y"], "the first line was erased, and its mark with it");

    let mut t = Terminal::new(10, 3, 100);
    t.write(b"  \x1b]133;A\x07\x1b[Cx");
    assert_eq!(rows(&t, 0, 1, Extras::ALL), ["  \x1b[1C\x1b]133;A\x07x"], "after a gap, where the cell is");
    t.write(b"\x1b[1;1H\x1b[2@");
    assert_eq!(rows(&t, 0, 1, Extras::ALL), ["\x1b[2C  \x1b[1C\x1b]133;A\x07x"], "moved with it");
}

#[test]
fn a_line_cut_short_keeps_its_oscs_whole_and_closes_a_link() {
    let line = format!("ab{OPEN}cdef{CLOSE}gh");
    assert_eq!(cut_line(&line, 4), format!("ab{OPEN}cd{CLOSE}"));
    assert_eq!(cut_line(&line, 7), format!("ab{OPEN}cdef{CLOSE}g"));
    assert_eq!(cut_line("\x1b]133;A\x07abc", 2), "\x1b]133;A\x07ab");
}

#[test]
fn links_and_marks_that_no_character_takes_cost_nothing_for_long() {
    let mut t = Terminal::new(20, 3, 100);
    let before = t.memory();
    for i in 0..40_000 {
        t.write(format!("\x1b]8;;http://example.com/{i:0>80}\x07\x1b]133;D;{i}\x07").as_bytes());
    }
    assert!(t.memory() < before + 6 * 1024 * 1024, "{} bytes", t.memory() - before);
    t.write(b"x\x1b]8;;\x07");
    let [row] = &rows(&t, 0, 1, Extras::ALL)[..] else { panic!() };
    assert!(row.starts_with("\x1b]133;D;") && row.contains(&format!("http://example.com/{:0>80}", 39_999)), "{row:?}");
}
