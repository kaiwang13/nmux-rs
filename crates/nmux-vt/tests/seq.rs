//! `test/unit/seq.test.js`

use nmux_vt::seq::{
    AbsoluteRow, QueryKind, RowForm, ScrollRegion, ScrollbackHostile, absolute_row, dec_private, is_bare_home,
    is_cursor_down_1, is_decrc, is_decsc, is_erase_line_2, is_query, is_scrollback_hostile, osc_number, query_kind,
    scroll_region,
};
use nmux_vt::{Lexer, Token};

/// Runs `check` on the one token `s` lexes to.
fn with_token<T>(s: &[u8], check: impl FnOnce(&Token<'_>) -> T) -> T {
    let mut check = Some(check);
    let mut result = None;
    Lexer::new(0).feed(s, |t| {
        let check = check.take().unwrap_or_else(|| panic!("expected one token for {s:?}"));
        result = Some(check(&t));
    });
    result.unwrap_or_else(|| panic!("expected a token for {s:?}"))
}

#[test]
fn query_kind_table() {
    use QueryKind::{Cpr, Da1, Da2, Decrqm, Decxcpr, Dsr5, Keyboard, OscColor, Other, Xtversion};
    let table: &[(&[u8], Option<QueryKind>)] = &[
        (b"\x1b[c", Some(Da1)),
        (b"\x1b[0c", Some(Da1)),
        (b"\x1b[1c", None),
        (b"\x1b[?1;2c", None),
        (b"\x1b[>c", Some(Da2)),
        (b"\x1b[>0c", Some(Da2)),
        (b"\x1b[>q", Some(Xtversion)),
        (b"\x1b[>0q", Some(Xtversion)),
        (b"\x1b[>1q", None),
        (b"\x1b[5n", Some(Dsr5)),
        (b"\x1b[6n", Some(Cpr)),
        (b"\x1b[?6n", Some(Decxcpr)),
        (b"\x1b[0n", None),
        (b"\x1b[?2026$p", Some(Decrqm)),
        (b"\x1b[?1049$p", Some(Decrqm)),
        (b"\x1b[2026$p", None),
        (b"\x1b[?2026;2$y", None),
        (b"\x1b[14t", Some(Other)),
        (b"\x1b[22;2t", Some(Other)),
        (b"\x1b[?u", Some(Keyboard)),
        (b"\x1b[?1u", None),
        (b"\x1b[u", None),
        (b"\x1b]10;?\x07", Some(OscColor)),
        (b"\x1b]11;?\x1b\\", Some(OscColor)),
        (b"\x1b]12;?\x07", Some(OscColor)),
        (b"\x1b]4;1;?\x07", Some(Other)),
        (b"\x1b]52;c;?\x07", Some(Other)),
        (b"\x1b]52;;?\x1b\\", Some(Other)),
        (b"\x1b]52;c;YQ==\x07", None),
        (b"\x1b]11;rgb:ffff/ffff/ffff\x07", None),
        (b"\x1b]0;title?\x07", None),
        (b"\x1bP+q6b31\x1b\\", Some(Other)),
        (b"\x1bP$qm\x1b\\", Some(Other)),
        (b"\x1bP>|xterm\x1b\\", None),
        (b"\x1b[m", None),
        (b"\x1b7", None),
        (b"x", None),
    ];
    for (s, kind) in table {
        assert_eq!(with_token(s, query_kind), *kind, "{s:?}");
        assert_eq!(with_token(s, is_query), kind.is_some(), "{s:?}");
    }
}

fn dec(s: &[u8]) -> Option<(Vec<u32>, bool)> {
    with_token(s, |t| dec_private(t).map(|d| (d.modes().collect(), d.set)))
}

#[test]
fn dec_private_modes() {
    assert_eq!(dec(b"\x1b[?1049h"), Some((vec![1049], true)));
    assert_eq!(dec(b"\x1b[?25;2004l"), Some((vec![25, 2004], false)));
    assert_eq!(dec(b"\x1b[?h"), Some((vec![], true)));
    assert_eq!(dec(b"\x1b[25h"), None);
    assert_eq!(dec(b"\x1b[?2026$p"), None);
}

#[test]
fn absolute_row_forms() {
    let row = |form, row, col| Some(AbsoluteRow { form, row, col });
    let at = |s: &[u8]| with_token(s, absolute_row);
    assert_eq!(at(b"\x1b[H"), row(RowForm::Home, 1, Some(1)));
    assert_eq!(at(b"\x1b[5;7H"), row(RowForm::Cup, 5, Some(7)));
    assert_eq!(at(b"\x1b[5H"), row(RowForm::Cup, 5, Some(1)));
    assert_eq!(at(b"\x1b[;9H"), row(RowForm::Cup, 1, Some(9)));
    assert_eq!(at(b"\x1b[0;0H"), row(RowForm::Cup, 1, Some(1)));
    assert_eq!(at(b"\x1b[3;4f"), row(RowForm::Hvp, 3, Some(4)));
    assert_eq!(at(b"\x1b[f"), row(RowForm::Hvp, 1, Some(1)));
    assert_eq!(at(b"\x1b[12d"), row(RowForm::Vpa, 12, None));
    assert_eq!(at(b"\x1b[?5H"), None);
    assert_eq!(at(b"\x1b[2A"), None);
}

#[test]
fn decsc_and_decrc() {
    assert!(with_token(b"\x1b7", is_decsc));
    assert!(with_token(b"\x1b[s", is_decsc));
    assert!(!with_token(b"\x1b[1;80s", is_decsc), "DECSLRM, not SCOSC");
    assert!(with_token(b"\x1b8", is_decrc));
    assert!(with_token(b"\x1b[u", is_decrc));
    assert!(!with_token(b"\x1b[<u", is_decrc), "kitty pop");
    assert!(!with_token(b"\x1b[?u", is_decrc));
    assert!(!with_token(b"\x1b#8", is_decrc), "DECALN");
}

#[test]
fn osc_numbers() {
    assert_eq!(with_token(b"\x1b]0;t\x07", osc_number), Some(0));
    assert_eq!(with_token(b"\x1b]52;c;YQ==\x07", osc_number), Some(52));
    assert_eq!(with_token(b"\x1b]112\x07", osc_number), Some(112));
    assert_eq!(with_token(b"\x1b]x;y\x07", osc_number), None);
    assert_eq!(with_token(b"\x1b[0m", osc_number), None);
}

#[test]
fn reset_pattern_helpers() {
    assert!(with_token(b"\x1b[2K", is_erase_line_2));
    assert!(!with_token(b"\x1b[K", is_erase_line_2));
    assert!(with_token(b"\x1b[1B", is_cursor_down_1));
    assert!(with_token(b"\x1b[B", is_cursor_down_1));
    assert!(!with_token(b"\x1b[2B", is_cursor_down_1));
    assert!(with_token(b"\x1b[H", is_bare_home));
    assert!(!with_token(b"\x1b[1;1H", is_bare_home));
}

#[test]
fn scroll_region_margins() {
    let at = |s: &[u8]| with_token(s, scroll_region);
    assert_eq!(at(b"\x1b[2;20r"), Some(ScrollRegion { top: 2, bottom: Some(20) }));
    assert_eq!(at(b"\x1b[r"), Some(ScrollRegion { top: 1, bottom: None }));
    assert_eq!(at(b"\x1b[;20r"), Some(ScrollRegion { top: 1, bottom: Some(20) }));
    assert_eq!(at(b"\x1b[5r"), Some(ScrollRegion { top: 5, bottom: None }));
    assert_eq!(at(b"\x1b[0;0r"), Some(ScrollRegion { top: 1, bottom: None }));
    assert_eq!(at(b"\x1b[1:2;3r"), Some(ScrollRegion { top: 1, bottom: Some(3) }), "NaN || 1, in the Node code");
    assert_eq!(at(b"\x1b[?5r"), None);
}

#[test]
fn scrollback_hostile_census_table() {
    use ScrollbackHostile::{Alt47, Alt1047, Decstbm, Ed2, Ed3, Ris, Sd, Su};
    let table: &[(&[u8], Option<ScrollbackHostile>)] = &[
        (b"\x1b[2J", Some(Ed2)),
        (b"\x1b[3J", Some(Ed3)),
        (b"\x1b[J", None),
        (b"\x1b[?2J", None),
        (b"\x1bc", Some(Ris)),
        (b"\x1b[1;20r", Some(Decstbm)),
        (b"\x1b[r", None),
        (b"\x1b[3S", Some(Su)),
        (b"\x1b[S", Some(Su)),
        (b"\x1b[2T", Some(Sd)),
        (b"\x1b[?47h", Some(Alt47)),
        (b"\x1b[?1047h", Some(Alt1047)),
        (b"\x1b[?1047l", None),
        (b"\x1b[?1049h", None),
        (b"\x1b[?25;47h", Some(Alt47)),
        (b"\x1b[H", None),
        (b"text", None),
    ];
    for (s, hostile) in table {
        assert_eq!(with_token(s, is_scrollback_hostile), *hostile, "{s:?}");
    }
}
