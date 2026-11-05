use nmux_history::format::{Line, Mark, first_row_of, plain};

#[test]
fn every_kind_of_line_reads_back_as_it_was_written() {
    let lines = [
        Line::Row { text: "\x1b[1mbold\x1b[0m", continues: false },
        Line::Row { text: "", continues: true },
        Line::Time(1_793_577_600_000),
        Line::Lost(12),
        Line::Mark(Mark { generation: 3, offset: 1 << 40, lines: 99 }),
    ];
    let mut text = String::new();
    for l in &lines {
        l.write_to(&mut text);
    }
    assert_eq!(text, ".\x1b[1mbold\x1b[0m\n+\n@1793577600000\n!12\n=3:1099511627776:99\n");
    let read: Vec<_> = text.lines().map(|l| Line::parse(l).unwrap()).collect();
    assert_eq!(read, lines);
}

#[test]
fn a_line_that_is_none_of_them_is_skipped() {
    for bad in ["", "x", "@", "@soon", "!-1", "=1:2", "=1:2:3:4", "=a:b:c"] {
        assert_eq!(Line::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_file_is_named_after_its_first_row() {
    assert_eq!(first_row_of("spool-0"), Some(0));
    assert_eq!(first_row_of("spool-120034"), Some(120_034));
    for other in ["meta.json", "spool-", "spool-1.new", "spool-x", "pool-1"] {
        assert_eq!(first_row_of(other), None, "{other}");
    }
}

#[test]
fn plain_turns_moves_into_spaces_and_drops_the_rest() {
    assert_eq!(plain("no colours"), "no colours");
    assert_eq!(plain("\x1b[31mred\x1b[0m\x1b[3Cgap\x1b[Cone\x1b[0Czero"), "red   gap one zero");
    assert_eq!(plain("\x1b[38;5;1mx\x1b[m"), "x");
    assert_eq!(plain("a\x1b[?25hb"), "a\x1b[?25hb", "what the Node code leaves, this leaves");
    assert_eq!(plain("a \x1b]8;;http://x\x1b\\\x1b[0;1mlink\x1b]8;;\x07\x1b[0m b"), "a link b", "a link is text");
    assert_eq!(plain("\x1b]133;A\x07$ x\x1bOq"), "$ x\x1bOq");
    assert_eq!(plain("a\x1b]8;;unended"), "a\x1b]8;;unended", "what is not one stays");
}
