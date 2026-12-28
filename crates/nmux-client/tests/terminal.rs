//! `test/unit/termcolors.test.js`, without the I/O wrapper, whose flow is the attach core's and tested there; and what
//! `terminal.js` reads from bytes.

use nmux_client::reconnect::{ReconnectPolicy, RejoinPolicy};
use nmux_client::termcolors::{Colors, is_color, is_color_reply, parse_color_replies, without_replies};
use nmux_client::terminal::{KittyTracker, MouseReport, detach_bytes, mouse_report, parse_cpr, without_keyboard_reply};
use nmux_client::text::{Leaving, Words, help};
use nmux_io::Time;
use serde_json::json;

fn colors(fg: Option<&str>, bg: Option<&str>) -> Colors {
    Colors { fg: fg.map(str::to_owned), bg: bg.map(str::to_owned) }
}

#[test]
fn only_the_rgb_reply_form_is_a_colour() {
    for good in ["rgb:1e1e/2222/2727", "rgb:c5/c8/c6", "rgb:1/2/3"] {
        assert!(is_color(good.as_bytes()), "{good}");
    }
    for bad in [
        "#1e1e2227",
        "rgba:1e1e/2222/2727/ffff",
        "rgb:1e1e/2222",
        "rgb:1e1e/2222/2727/",
        "",
        "rgb:x/y/z",
        "rgb:1e1e/2222/27271",
    ] {
        assert!(!is_color(bad.as_bytes()), "{bad}");
    }
}

#[test]
fn replies_are_read_with_either_terminator_in_either_order_among_junk() {
    let fg = Some("rgb:c5c5/c8c8/c6c6");
    let bg = Some("rgb:1e1e/2222/2727");
    assert_eq!(
        parse_color_replies(b"\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\\x1b]11;rgb:1e1e/2222/2727\x1b\\"),
        colors(fg, bg)
    );
    assert_eq!(parse_color_replies(b"\x1b]10;rgb:c5c5/c8c8/c6c6\x07\x1b]11;rgb:1e1e/2222/2727\x07"), colors(fg, bg));
    assert_eq!(parse_color_replies(b"\x1b]11;rgb:1e1e/2222/2727\x07\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\"), colors(fg, bg));
    let junk = b"garbage\x1b[6n\x1b]10;rgb:c5c5/c8c8/c6c6\x1b\\more junk\x1b]11;rgb:1e1e/2222/2727\x07\x1b[?25h";
    assert_eq!(parse_color_replies(junk), colors(fg, bg));
}

#[test]
fn a_reply_in_another_form_is_none_and_a_later_one_wins() {
    assert_eq!(parse_color_replies(b"\x1b]10;#1e1e2227\x1b\\"), colors(None, None));
    assert_eq!(parse_color_replies(b"\x1b]11;rgba:1e1e/2222/2727/ffff\x07"), colors(None, None));
    assert_eq!(parse_color_replies(b""), colors(None, None));
    assert_eq!(parse_color_replies(b"no osc replies here at all"), colors(None, None));
    assert_eq!(
        parse_color_replies(b"\x1b]10;rgb:0000/0000/0000\x07\x1b]10;rgb:ffff/ffff/ffff\x07"),
        colors(Some("rgb:ffff/ffff/ffff"), None)
    );
}

#[test]
fn what_is_typed_while_the_terminal_is_asked_is_what_is_left_without_the_answers() {
    assert_eq!(without_replies(b"ab\x1b]10;rgb:cccc/cccc/cccc\x1b\\c\x1b]11;rgb:1e1e/1e1e/1e1e\x07"), b"abc");
    assert!(is_color_reply(b"\x1b]11;rgb:1e1e/1e1e/1e1e\x07"));
    assert!(!is_color_reply(b"\x1b]11;rgb:1e1e/1e1e/1e1e\x07x"));
    assert!(!is_color_reply(b"x"));
}

#[test]
fn a_cursor_report_is_found_wherever_it_is() {
    let cpr = parse_cpr(b"ab\x1b[12;40Rcd").unwrap();
    assert_eq!((cpr.row, cpr.col, cpr.index, cpr.length), (12, 40, 2, 8));
    assert_eq!(parse_cpr(b"\x1b[12;R"), None);
    assert_eq!(parse_cpr(b"\x1b[;1R\x1b[3;4R").map(|c| c.row), Some(3));
}

#[test]
fn kitty_keyboard_modes_are_counted_so_detaching_pops_only_what_was_pushed() {
    let mut k = KittyTracker::default();
    k.feed(b"\x1b[>1u\x1b[>");
    assert_eq!((k.depth(), k.flags()), (1, 1));
    k.feed(b"3u\x1b[<u\x1b[>1u\x1b[>1u");
    assert_eq!(k.depth(), 3);
    k.feed(b"\x1b[=5;1u");
    assert_eq!((k.depth(), k.flags()), (3, 5), "a set changes the entry on top");
    k.feed(b"\x1b[<5u");
    assert_eq!((k.depth(), k.flags()), (0, 0));
    k.feed(b"\x1b[>1u\x1bc");
    assert_eq!(k.depth(), 0, "RIS takes everything off");
    // off the alternate screen they were pushed on, before it is left
    assert!(detach_bytes(24, true, 2, false).ends_with("\x1b[<2u\x1b[?1049l\x1b[24;1H\r\n"));
    assert!(detach_bytes(0, false, 1, false).ends_with("\x1b7\x1b[r\x1b8\x1b[<u\x1b[1;1H\r\n"));
    // with nmux's bar on it, the last row is cleared to be the fresh line, rather than scrolled up into the screen
    assert!(detach_bytes(24, false, 0, true).ends_with("\x1b7\x1b[r\x1b8\x1b[24;1H\x1b[2K"));
}

#[test]
fn a_terminal_that_answers_the_keyboard_question_speaks_the_protocol_and_its_answer_is_not_typing() {
    assert_eq!(without_keyboard_reply(b"a\x1b[?0ub"), (b"ab".to_vec(), true));
    assert_eq!(without_keyboard_reply(b"\x1b[?13u"), (Vec::new(), true));
    assert_eq!(without_keyboard_reply(b"a\x1b[?ub"), (b"a\x1b[?ub".to_vec(), false), "a question, not an answer");
    assert_eq!(without_keyboard_reply(b"\x1b[?1;2c"), (b"\x1b[?1;2c".to_vec(), false));
}

#[test]
fn reconnecting_backs_off_and_gives_up_after_two_minutes() {
    let mut r = ReconnectPolicy::default();
    let t = Time::from_ms(1000);
    let delays: Vec<_> = (0..7).map(|_| r.next(false, t)).collect();
    assert_eq!(delays, [500, 1000, 2000, 4000, 5000, 5000, 5000].map(Some));
    assert_eq!(r.next(true, t.after(1000)), Some(0));
    assert_eq!(r.next(false, t.after(120_001)), None);
    r.reset();
    assert_eq!(r.next(false, t.after(200_000)), Some(500));
}

#[test]
fn falling_behind_is_forgiven_so_many_times_in_a_window_and_snapshot_timeouts_in_a_row() {
    let mut r = RejoinPolicy::new(3, 300_000);
    let t = Time::from_ms(0);
    assert!((0..3).all(|i| r.allow_overflow(t.after(i))));
    assert!(!r.allow_overflow(t.after(10)));
    assert!(r.allow_overflow(t.after(300_001)));
    assert!(r.allow_snapshot_timeout() && r.allow_snapshot_timeout());
    assert!(!r.allow_snapshot_timeout());
    r.on_snapshot_end();
    assert!(r.allow_snapshot_timeout());
}

#[test]
fn the_words_are_the_node_clients() {
    let w = Words::default();
    let others = |n| w.detach_line(Leaving::Detached, "api", n, "09:05", None);
    assert_eq!(others(0), "\x1b[2m── nmux · detached from api 09:05 · still running · nmux a api ──\x1b[0m\r\n");
    assert!(others(1).contains("still running (1 other client) ·"));
    assert!(others(2).contains("still running (2 other clients) ·"));
    assert!(
        w.detach_line(Leaving::GaveUp, "api", 0, "09:05", Some("why")).contains("disconnected from api 09:05 · why ──")
    );
    assert!(w.detach_line(Leaving::Lost, "api", 0, "09:05", None).contains("lost connection to api 09:05 ──"));
    assert_eq!(
        w.floor_message("BELOW_FLOOR", (10, 5), (20, 1), "api", false, 2),
        "nmux: this terminal is 10x5 — below the 20-column floor for shared sessions\r\n     resize it (I will attach automatically)\r\n     (Ctrl+C gives up)\r\n"
    );
    let keys = nmux_client::config::Config::default().keys();
    assert_eq!(
        help("nmux", "api", &keys),
        [
            "nmux · api",
            "",
            "  Ctrl+\\ d       detach",
            "  Ctrl+\\ c       who is attached",
            "  Ctrl+\\ k       detach every other terminal",
            "  Ctrl+\\ h       history, in a pager",
            "  Ctrl+\\ s       the bar at the bottom, on or off",
            "  Ctrl+\\ ?       this help",
            "  Ctrl+\\ Ctrl+\\  send a literal Ctrl+\\",
            "",
            "Any key to go back."
        ]
    );
}

#[test]
fn a_program_that_embeds_nmux_says_what_it_says_in_its_own_words() {
    let w = Words::default().over(&json!({
        "brand": "acme",
        "nestEnv": "ACME_ID",
        "detachedMany": "── acme · detached from {name} {time} · {others} others · acme a {name} ──",
        "kicked": "── acme · {name} {time} by acme kick ──",
        "tooNarrow": "acme: {cols}x{rows}, below {need}\nwiden it",
        "tooNarrowShrink": "acme: {cols}x{rows}, below {need}\nwiden it · acme attach {name} --shrink (min {hardMinCols} cols)",
        "lost": 7,
    }));
    assert_eq!(w.brand, "acme");
    assert_eq!(
        w.detach_line(Leaving::Detached, "{time}", 3, "09:05", None),
        "\x1b[2m── acme · detached from {time} 09:05 · 3 others · acme a {time} ──\x1b[0m\r\n",
        "what fills a hole is not filled in again"
    );
    assert!(
        w.detach_line(Leaving::Detached, "api", 0, "09:05", None).contains("── nmux · detached from api"),
        "the rest are nmux's"
    );
    assert!(w.detach_line(Leaving::Kicked, "api", 0, "09:05", None).contains("by acme kick"));
    assert!(
        w.detach_line(Leaving::Lost, "api", 0, "09:05", None).contains("── nmux · lost"),
        "what is not text is passed over"
    );
    let narrow = |shrink, cols| w.floor_message("BELOW_FLOOR", (cols, 30), (80, 1), "api", shrink, 40);
    assert_eq!(narrow(false, 60), "acme: 60x30, below 80\r\nwiden it · acme attach api --shrink (min 40 cols)\r\n");
    assert_eq!(narrow(true, 60), "acme: 60x30, below 80\r\nwiden it\r\n", "--shrink is given");
    assert_eq!(narrow(false, 30), "acme: 30x30, below 80\r\nwiden it\r\n", "too narrow even for --shrink");
    assert_eq!(w.precheck(true, true, Some("ab12cd34")).map(|(c, _)| c), Some(2));
    assert_eq!(
        w.precheck(false, true, None).map(|(_, m)| m).as_deref(),
        Some("acme: attach needs an interactive terminal (stdin and stdout must both be a TTY)")
    );
}

#[test]
fn a_report_of_the_mouse_is_read_whole_or_not_at_all() {
    let m = |button, col, row, up| Some(MouseReport { button, col, row, up });
    assert_eq!(mouse_report(b"\x1b[<0;12;3M"), m(0, 12, 3, false));
    assert_eq!(mouse_report(b"\x1b[<35;500;200m"), m(35, 500, 200, true));
    assert_eq!(mouse_report(b"\x1b[<32;-3;7M"), m(32, 0, 7, false), "a drag past the edge");
    let bad: [&[u8]; 9] = [
        b"\x1b[<0;12M",
        b"\x1b[<0;1;2;3M",
        b"\x1b[<M",
        b"\x1b[<;;M",
        b"\x1b[<0;1;2",
        b"\x1b[M !!",
        b"\x1b[A",
        b"a",
        b"",
    ];
    for b in bad {
        assert_eq!(mouse_report(b), None, "{b:?}");
    }
}
