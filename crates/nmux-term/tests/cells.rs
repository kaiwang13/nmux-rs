//! `test/unit/cells.test.js`, translated, and the rest of what the server reads: rows as text, lines that keep their
//! identity, and row numbers that stay true.

use nmux_term::cells::{
    Extras, continues, cut_line, first_written_line, logical_lines, serialize_flow, serialize_rows,
};
use nmux_term::{LineBuf, Terminal};

fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(cols, rows, 1000)
}

/// Every cell of row `y` of the screen, as `cellKeys` describes it.
fn cell_keys(t: &Terminal, y: usize) -> String {
    let b = t.active();
    let mut line = LineBuf::new();
    assert!(b.read_line(b.base_y() + y, &mut line));
    let mut out = Vec::new();
    for x in 0..t.cols() {
        let c = line.cell(x);
        let mut chars = String::new();
        line.chars(x, &mut chars);
        let mut key = String::new();
        nmux_term::cells::attr_key(c.attr, &mut key);
        out.push(format!("{chars},{},{key}", c.width()));
    }
    out.join("|")
}

/// Writes `src` into one terminal, serializes row 0, writes that into a second terminal, and compares cells.
fn round_trip(src: &str) -> (String, bool) {
    let mut a = term(40, 5);
    a.write(src.as_bytes());
    let row = serialize_rows(&a.normal(), 0, 1, None, Extras::NONE).remove(0);
    let mut b = term(40, 5);
    b.write(row.as_bytes());
    let same = cell_keys(&a, 0) == cell_keys(&b, 0);
    (row, same)
}

#[test]
fn serialize_rows_round_trips() {
    for (label, src) in [
        ("plain text", "hello world"),
        (
            "bold, dim, italic, underline, inverse, strikethrough",
            "\x1b[1mB\x1b[22;2mD\x1b[22;3mI\x1b[23;4mU\x1b[24;7mV\x1b[27;9mS\x1b[0m.",
        ),
        ("16-color fg/bg keep their mode", "\x1b[31mr\x1b[92mg\x1b[44mb\x1b[103my\x1b[0m"),
        ("256-color and truecolor", "\x1b[38;5;208mo\x1b[48;5;17mn\x1b[38;2;215;119;87mt\x1b[48;2;0;0;0mu\x1b[0m"),
        ("wide characters", "a你好b"),
        ("never-written cells stay empty (CUF)", "a\x1b[10Cb"),
        ("empty cells with a background (ECH)", "\x1b[44m\x1b[5X\x1b[0mz"),
        ("trailing background run is kept", "x\x1b[42m   \x1b[0m"),
    ] {
        let (row, same) = round_trip(src);
        assert!(same, "{label}: cells differ; serialized {row:?}");
    }
}

#[test]
fn trailing_cells_are_trimmed_and_attributes_reset() {
    let mut a = term(40, 5);
    a.write(b"\x1b[1mbold");
    assert_eq!(serialize_rows(&a.normal(), 0, 1, None, Extras::NONE), ["\x1b[0;1mbold\x1b[0m"]);
}

#[test]
fn max_cols_truncates_dropping_a_cut_wide_character() {
    let mut a = term(40, 5);
    a.write("abc你".as_bytes());
    assert_eq!(serialize_rows(&a.normal(), 0, 1, Some(4), Extras::NONE), ["abc"]);
}

#[test]
fn lines_whole_however_they_wrapped() {
    let mut t = term(5, 4);
    t.write(b"abcdefghij\r\nxy");
    let n = t.normal();
    assert_eq!(logical_lines(&n, 0, 3, false), ["abcdefghij", "xy"]);
    assert!(continues(&n, 0, 5));
    assert!(!continues(&n, 1, 5));
    assert_eq!(serialize_flow(&n, 0, 3, 5, Extras::NONE), "abcdefghij\r\nxy");
    assert_eq!(first_written_line(&n, 4), 0);
}

#[test]
fn cut_line_counts_as_node_does() {
    assert_eq!(cut_line("abc\x1b[2Cdef", 5), "abc\x1b[2C");
    assert_eq!(cut_line("\x1b[0;1mabc\x1b[0m", 4), "\x1b[0;1mabc\x1b[0m\x1b[0m");
    assert_eq!(cut_line("ab\x1b[2;3Ccd", 3), "ab\x1b[2;3C");
    assert_eq!(cut_line("ab\x1b[0Ccd", 3), "ab\x1b[0C");
    assert_eq!(cut_line("\x1b[?25habc", 2), "\x1b[?25hab\x1b[0m");
}

#[test]
fn a_line_keeps_its_identity_into_the_history_and_through_a_reflow() {
    let mut t = term(10, 3);
    t.write(b"first line that wraps\r\nsecond");
    let n = t.normal();
    let first = n.line_id(0).unwrap();
    let second = n.line_id(1).unwrap(); // the rest of the first line, wrapped
    assert_ne!(first, second);
    t.write(b"\r\n\r\n\r\n");
    let n = t.normal();
    assert_eq!(n.base_y(), 4);
    assert_eq!(n.find_line(first), Some(0));
    t.resize(30, 3);
    let n = t.normal();
    // the wrapped rows became one line, which is still the first
    assert_eq!(n.find_line(first), Some(0));
    assert_eq!(n.find_line(second), None);
    assert_eq!(n.line_text(0, true, 0, None).as_deref(), Some("first line that wraps"));
}

#[test]
fn row_numbers_go_on_through_trims_and_resets() {
    let mut t = Terminal::new(10, 2, 3);
    for i in 0..10 {
        t.write(format!("{i}\r\n").as_bytes());
    }
    // 10 lines went into a history of 3 below a screen of 2
    let n = t.normal();
    assert_eq!(n.len(), 5);
    assert_eq!(t.trimmed(), 6);
    assert_eq!(n.line_text(0, true, 0, None).as_deref(), Some("6"));
    t.write(b"\x1bc");
    assert_eq!(t.trimmed(), 11);
    t.write(b"\x1b[3J");
    assert_eq!(t.trimmed(), 11);
}

#[test]
fn the_main_screen_while_the_alternate_one_is_shown() {
    let mut t = term(10, 3);
    t.write(b"shell$ vim\x1b[?1049h\x1b[Hediting");
    assert!(t.alternate_active());
    assert_eq!(t.normal().line_text(0, true, 0, None).as_deref(), Some("shell$ vim"));
    assert_eq!(t.active().line_text(0, true, 0, None).as_deref(), Some("editing"));
    t.write(b"\x1b[?1049l");
    // DECRC keeps the cursor on the screen, so the pending wrap is gone
    assert_eq!(t.active().cursor_x(), 9);
}
