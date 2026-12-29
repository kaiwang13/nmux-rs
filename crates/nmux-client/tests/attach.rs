//! The attach client's own bookkeeping, with no terminal or server: what it writes and what it keeps. The first three are
//! `test/unit/attach-client.test.js`; the rest hold what the conformance suite sees through a real terminal.

use nmux_client::attach::{Attach, AttachFlags, Effect, Event, Identity, Options};
use nmux_client::config::Config;
use nmux_client::fonts::NerdFont;
use nmux_client::successor::{Successor, find};
use nmux_client::text::Words;
use nmux_io::{Now, Time};
use nmux_time::Zone;
use nmux_wire::{BarButton, Bye, ClientInfo, Control, Frame, FrameDecoder, PingPolicy, Size, State, Welcome};
use serde_json::{Value, json};

const SAVE: &str = "\x1b[22;2t";
const RESTORE: &str = "\x1b[23;2t";

struct Client {
    core: Attach,
    options: Options,
    now: Now,
    written: String,
    effects: Vec<Effect>,
}

impl Client {
    fn new(flags: AttachFlags) -> Self {
        Self::with(flags, false)
    }

    /// A client whose terminal wants nmux's bar, or not.
    fn with(flags: AttachFlags, bar: bool) -> Self {
        Self::taking(flags, bar, None)
    }

    /// And takes these of the program's clipboard writes.
    fn taking(flags: AttachFlags, bar: bool, clipboard: Option<&str>) -> Self {
        Self::built(flags, bar, false, clipboard)
    }

    /// A client whose terminal has nmux's bar over the session's last row.
    fn over() -> Self {
        Self::built(AttachFlags::default(), true, true, None)
    }

    fn built(flags: AttachFlags, bar: bool, bar_over: bool, clipboard: Option<&str>) -> Self {
        Self::keyed(flags, bar, bar_over, clipboard, &Config::default())
    }

    /// And has this configuration's keys.
    fn keyed(flags: AttachFlags, bar: bool, bar_over: bool, clipboard: Option<&str>, config: &Config) -> Self {
        let options = Options {
            name: "s".to_owned(),
            flags,
            keys: config.keys(),
            actions: vec!["history".to_owned()],
            rejoin_max: 3,
            rejoin_window_ms: 300_000,
            floor_cols: 2,
            floor_rows: 1,
            hard_min_cols: 2,
            words: Words::default(),
            esc_flush_ms: 40,
            paste_idle_close_ms: 1500,
            cols: 80,
            rows: 24,
            zone: Zone::utc(),
            bar,
            bar_over,
            truecolor: false,
            release: None,
            again: false,
            nerd_font: if bar_over { NerdFont::Yes } else { NerdFont::No },
            clipboard: clipboard.map(str::to_owned),
        };
        let core = Attach::new(options.clone());
        Self {
            core,
            options,
            now: Now { time: Time::from_ms(1000), wall_ms: 0 },
            written: String::new(),
            effects: Vec::new(),
        }
    }

    fn on(&mut self, event: Event<'_>) {
        self.core.on_event(event, self.now);
        for e in self.core.take_effects() {
            if let Effect::Write(bytes) = &e {
                self.written.push_str(&String::from_utf8_lossy(bytes));
            }
            self.effects.push(e);
        }
    }

    fn input(&mut self, s: &str) {
        self.on(Event::Input(s.as_bytes()));
    }

    fn control(&mut self, msg: Control) {
        self.on(Event::Frame(Frame::Control(msg)));
    }

    fn advance(&mut self, ms: u64) {
        self.now = self.now.after(ms);
        self.on(Event::Tick);
    }

    /// The messages and input sent since this was last asked.
    fn sent(&mut self) -> Vec<Sent> {
        let bytes = self.core.out().pending().to_vec();
        self.core.out().clear();
        let mut out = Vec::new();
        let mut decoder = FrameDecoder::new();
        let mut used = 0;
        while let Some((frame, len)) = decoder.decode(&bytes[used..]).unwrap() {
            out.push(match frame {
                Frame::Control(c) => Sent::Control(serde_json::to_value(&c).unwrap()),
                Frame::Input(b) => Sent::Input(String::from_utf8_lossy(b).into_owned()),
                other => panic!("{other:?}"),
            });
            used += len;
        }
        out
    }

    fn connects(&self) -> usize {
        self.effects.iter().filter(|e| matches!(e, Effect::Connect)).count()
    }

    /// Started, the colours asked and not answered, the cursor measured, connected and welcomed.
    fn connected(flags: AttachFlags) -> Self {
        let mut c = Self::new(flags);
        c.on(Event::Start);
        c.advance(200);
        c.input("\x1b[5;1R");
        assert_eq!(c.connects(), 1);
        c.on(Event::Connected(&Identity { label: "ssh pts/1".to_owned(), pid: 7, ..Identity::default() }));
        c.control(Control::Welcome(welcome()));
        c
    }

    /// And joined.
    fn live(flags: AttachFlags) -> Self {
        let mut c = Self::connected(flags);
        c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
        c.control(Control::SnapshotEnd);
        c
    }
}

#[derive(Debug, PartialEq)]
enum Sent {
    Control(Value),
    Input(String),
}

fn welcome() -> Welcome {
    Welcome {
        proto: 1,
        id: "abc".to_owned(),
        client_id: "c1".to_owned(),
        lifecycle: "RUNNING".to_owned(),
        ping: PingPolicy { interval_ms: 5000, timeout_ms: 20000 },
        ..Welcome::default()
    }
}

fn count(s: &str, part: &str) -> usize {
    s.matches(part).count()
}

fn is_t(v: &Sent, t: &str) -> bool {
    matches!(v, Sent::Control(c) if c["t"] == t)
}

#[test]
fn leaving_while_reconnecting_gives_the_terminal_its_title_back() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Lost);
    c.advance(500);
    assert_eq!(c.connects(), 2, "it tries again");
    c.on(Event::Lost);
    assert_eq!(count(&c.written, SAVE), 1, "one save, however many attempts");
    c.on(Event::Terminate);
    assert_eq!(count(&c.written, RESTORE), 1);
}

#[test]
fn a_size_refusal_while_reconnecting_gives_the_title_back_too_and_forgets_what_was_typed() {
    let mut c = Client::connected(AttachFlags::default());
    c.input("typed during the join");
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.on(Event::Lost);
    c.advance(500);
    c.on(Event::Connected(&Identity::default()));
    c.control(Control::Welcome(welcome()));
    c.input("more");
    c.control(Control::Refuse {
        code: "TOO_SHORT".to_owned(),
        need: Some(Size { cols: 2, rows: 40 }),
        text: String::new(),
    });
    assert_eq!(count(&c.written, RESTORE), 1);
    assert!(c.written.contains("below the 40-row floor"));
    c.sent();
    c.on(Event::Resized { cols: 80, rows: 50 });
    c.on(Event::Connected(&Identity::default()));
    c.control(Control::Welcome(welcome()));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    assert!(!c.sent().iter().any(|s| matches!(s, Sent::Input(_))), "it could be hours before this terminal joins");
}

#[test]
fn a_redraw_that_never_comes_does_not_silence_the_terminal() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[?1049hfull screen")));
    c.input("\x1c?");
    assert!(c.written.ends_with("Any key to go back."));
    c.input("x");
    assert!(c.sent().iter().any(|s| is_t(s, "RESYNC")));
    c.on(Event::Frame(Frame::Output(b"dropped while waiting")));
    assert!(!c.written.contains("dropped"));
    c.advance(3000);
    c.on(Event::Frame(Frame::Output(b"shown again")));
    assert!(c.written.contains("shown again"));
}

#[test]
fn what_is_typed_while_the_terminal_is_asked_its_colours_is_the_sessions_and_the_colours_are_said() {
    let mut c = Client::new(AttachFlags::default());
    c.on(Event::Start);
    assert!(c.written.starts_with("\x1b[?u\x1b]10;?\x1b\\\x1b]11;?\x1b\\"));
    c.input("ab\x1b]10;rgb:cccc/cccc/cccc\x1b\\c");
    c.input("\x1b]11;rgb:1e1e/1e1e/1e1e\x07");
    assert!(c.written.ends_with("\x1b[6n"), "answered: the cursor is measured at once");
    c.input("\x1b[3;1R");
    c.on(Event::Connected(&Identity {
        tty: Some("/dev/pts/9".to_owned()),
        terminal: Some("t".to_owned()),
        ..Identity::default()
    }));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["colors"], serde_json::json!({ "fg": "rgb:cccc/cccc/cccc", "bg": "rgb:1e1e/1e1e/1e1e" }));
    assert_eq!(hello["cursorRow"], 3);
    assert_eq!(hello["terminal"], "t");
    assert_eq!(hello["resume"], Value::Null);
    assert_eq!(hello["keyboard"], Value::Null, "no keyboard flags on it");
    assert_eq!(hello["clipboard"], Value::Null, "it takes no clipboard writes");
    assert_eq!(
        hello["flags"],
        serde_json::json!({ "shrink": false, "allowGated": false, "allowSetup": false, "view": false, "bar": false, "truecolor": false, "buttons": true })
    );
    c.control(Control::Welcome(welcome()));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    assert_eq!(c.sent(), [Sent::Input("abc".to_owned())]);
}

#[test]
fn colours_a_terminal_says_once_it_is_attached_go_to_the_server() {
    let mut c = Client::new(AttachFlags::default());
    c.on(Event::Start);
    c.advance(200);
    c.input("\x1b[3;1R");
    c.on(Event::Connected(&Identity::default()));
    c.control(Control::Welcome(welcome()));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.sent();
    c.input("\x1b]11;rgb:ffff/ffff/ffff\x1b\\");
    assert_eq!(c.sent(), [Sent::Input("\x1b]11;rgb:ffff/ffff/ffff\x1b\\".to_owned())]);
}

#[test]
fn a_terminal_without_the_kitty_protocol_has_its_keys_put_in_the_form_the_program_asked_for() {
    let mut c = Client::live(AttachFlags::default());
    c.sent();
    c.input("a\x03");
    assert_eq!(c.sent(), [Sent::Input("a\x03".to_owned())], "no flags, no change");
    c.on(Event::Frame(Frame::Output(b"\x1b[>1u")));
    c.input("aA\r\x03\x1bx\x1b\r");
    assert_eq!(c.sent(), [Sent::Input("aA\r\x1b[99;5u\x1b[120;3u\x1b[13;3u".to_owned())]);
    c.input("\x1b");
    c.advance(50);
    assert_eq!(c.sent(), [Sent::Input("\x1b[27u".to_owned())], "Esc, which can be read as nothing else");
    c.on(Event::Frame(Frame::Output(b"\x1b[=9;1u")));
    c.input("aA\r");
    assert_eq!(c.sent(), [Sent::Input("\x1b[97u\x1b[97;2u\x1b[13u".to_owned())], "every key");
    c.on(Event::Frame(Frame::Output(b"\x1b[<u")));
    c.input("\x03");
    assert_eq!(c.sent(), [Sent::Input("\x03".to_owned())]);
}

#[test]
fn a_terminal_that_speaks_the_kitty_protocol_says_so_and_its_keys_go_as_they_come() {
    let mut c = Client::new(AttachFlags::default());
    c.on(Event::Start);
    c.input("\x1b[?0u\x1b]10;rgb:cccc/cccc/cccc\x1b\\\x1b]11;rgb:1e1e/1e1e/1e1e\x07");
    c.input("\x1b[3;1R");
    c.on(Event::Connected(&Identity::default()));
    c.control(Control::Welcome(welcome()));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.on(Event::Frame(Frame::Output(b"\x1b[>1u")));
    c.sent();
    c.input("\x1b[99;5u\x03");
    assert_eq!(c.sent(), [Sent::Input("\x1b[99;5u\x03".to_owned())]);
}

#[test]
fn a_terminal_still_holding_keyboard_flags_a_server_told_it_says_so_when_it_says_hello_again() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[>5u")));
    c.on(Event::Lost);
    c.advance(500);
    c.sent();
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["keyboard"], 5);
    // the join takes them off, and the terminal has none to say the next time
    c.control(Control::Welcome(welcome()));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.on(Event::Frame(Frame::Output(b"\x1b[<u")));
    c.control(Control::SnapshotEnd);
    c.on(Event::Lost);
    c.advance(1000);
    c.sent();
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["keyboard"], Value::Null);
}

#[test]
fn an_overlay_over_the_programs_alternate_screen_takes_its_keyboard_flags_off_there_before_leaving_it() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[?1049h\x1b[>1u")));
    c.input("\x1c?");
    c.sent();
    let from = c.written.len();
    c.input("x");
    assert!(c.written[from..].starts_with("\x1b[<u\x1b[?1049l"), "{:?}", &c.written[from..]);
    let sent = c.sent();
    let Some(Sent::Control(resync)) = sent.iter().find(|s| is_t(s, "RESYNC")) else { panic!("{sent:?}") };
    assert_eq!(resync["keyboard"], Value::Null, "it holds none now");
}

#[test]
fn an_overlay_over_the_main_screen_leaves_its_keyboard_flags_where_they_are() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[>1u")));
    c.input("\x1c?");
    let from = c.written.len();
    c.input("x");
    assert!(!c.written[from..].contains("\x1b[<"), "{:?}", &c.written[from..]);
    c.on(Event::Terminate);
    assert_eq!(count(&c.written, "\x1b[<u"), 1, "taken off when it leaves");
}

#[test]
fn a_terminal_that_leaves_has_a_tasks_progress_taken_off_and_keeps_the_colours() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b]11;#101010\x07\x1b]9;4;1;")));
    c.on(Event::Frame(Frame::Output(b"40\x1b\\")));
    c.on(Event::Terminate);
    assert_eq!(count(&c.written, "\x1b]9;4;0\x07"), 1, "{:?}", c.written);
    assert!(["\x1b]104", "\x1b]11;rgb", "\x1b]111"].iter().all(|r| !c.written.contains(r)), "the colours stay");

    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b]9;4;3\x07\x1b]9;4;0\x07\x1b]9;hello\x07")));
    let from = c.written.len();
    c.on(Event::Terminate);
    assert!(!c.written[from..].contains("\x1b]9;4"), "none showing");
}

#[test]
fn a_terminal_that_does_not_answer_is_measured_after_a_moment_and_full_says_it_is_new() {
    let mut c = Client::new(AttachFlags { full: true, ..AttachFlags::default() });
    c.on(Event::Start);
    c.advance(199);
    assert!(!c.written.contains("\x1b[6n"));
    c.advance(1);
    assert!(c.written.contains("\x1b[6n"));
    c.advance(300);
    assert_eq!(c.connects(), 1, "no answer to where the cursor is either");
    c.on(Event::Connected(&Identity { terminal: Some("t".to_owned()), ..Identity::default() }));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["cursorRow"], 24, "the bottom row");
    assert_eq!(hello["terminal"], Value::Null);
}

#[test]
fn a_terminal_with_the_bar_gives_the_session_every_row_but_the_last_and_ctrl_s_gives_it_back() {
    let mut c = Client::with(AttachFlags::default(), true);
    c.on(Event::Start);
    c.advance(200);
    c.input("\x1b[5;1R");
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(
        (hello["rows"].clone(), hello["flags"]["bar"].clone()),
        (json!(23), json!(true)),
        "the bar's row is not the session's"
    );
    assert_eq!(hello["cursorRow"], 5, "where the cursor really is");
    c.control(Control::Welcome(Welcome { bar: Some(true), ..welcome() }));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.sent();
    c.input("\x1cs");
    assert!(
        c.written.ends_with("\x1b7\x1b[r\x1b[24;1H\x1b[2K\x1b8"),
        "its row given back, cleared, the cursor where it was"
    );
    assert_eq!(c.sent(), [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 24, "bar": false }))]);
    c.input("\x1cs");
    assert_eq!(c.sent(), [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 23, "bar": true }))]);
    c.on(Event::Resized { cols: 80, rows: 5 });
    assert!(c.written.ends_with("\x1b7\x1b[r\x1b[5;1H\x1b[2K\x1b8"), "a terminal too short for it keeps every row");
    assert_eq!(c.sent(), [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 5, "bar": false }))]);
    c.on(Event::Resized { cols: 80, rows: 24 });
    c.sent();
    c.input("\x1cd");
    assert!(
        c.written.contains("\x1b7\x1b[r\x1b8") && c.written.contains("\x1b[24;1H\x1b[2K"),
        "leaving gives the row back"
    );
}

#[test]
fn a_terminal_with_the_bar_over_the_sessions_last_row_gives_the_session_every_row_and_leaves_the_bar_to_the_server() {
    let mut c = Client::over();
    c.on(Event::Start);
    c.advance(200);
    c.input("\x1b[5;1R");
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(
        (hello["rows"].clone(), hello["flags"]["bar"].clone(), hello["flags"]["over"].clone()),
        (json!(24), json!(false), json!(true)),
        "every row is the session's"
    );
    c.control(Control::Welcome(Welcome { bar: Some(true), ..welcome() }));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.sent();
    let before = c.written.len();
    c.input("\x1cs");
    assert_eq!(&c.written[before..], "", "the row is the session's: the server takes the bar off it");
    assert_eq!(
        c.sent(),
        [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 24, "bar": false, "over": false }))]
    );
    c.input("\x1cs");
    assert_eq!(c.sent(), [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 24, "bar": false, "over": true }))]);
    c.input("\x1cd");
    assert!(c.written.contains("\x1b[24;1H\x1b[2K"), "leaving clears the row it was on");
}

#[test]
fn a_terminal_whose_server_draws_no_bar_keeps_its_last_row() {
    let mut c = Client::with(AttachFlags::default(), true);
    c.on(Event::Start);
    c.advance(200);
    c.input("\x1b[5;1R");
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["rows"], 23, "it asks for the bar");
    c.control(Control::Welcome(welcome())); // a server from before there was a bar says nothing of it
    assert_eq!(
        c.sent(),
        [Sent::Control(json!({ "t": "RESIZE", "cols": 80, "rows": 24, "bar": false }))],
        "the row is the session's again"
    );
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.on(Event::Resized { cols: 90, rows: 30 });
    assert_eq!(c.sent(), [Sent::Control(json!({ "t": "RESIZE", "cols": 90, "rows": 30, "bar": false }))]);
    c.input("\x1cd");
    assert!(
        c.written.contains("\x1b[30;1H\r\n") && !c.written.contains("\x1b[30;1H\x1b[2K"),
        "it leaves as a terminal with no bar does: {:?}",
        c.written
    );
}

#[test]
fn a_key_lends_the_terminal_to_the_history_and_it_joins_again_over_the_screen_it_left() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[?1049h\x1b[?1000h")));
    c.sent();
    c.input("\x1ch");
    let sent = c.sent();
    let Sent::Control(detach) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(detach, &serde_json::json!({ "t": "DETACH", "received": 16, "drain": true }));
    c.on(Event::Frame(Frame::Output(b"what came before goodbye")));
    c.control(Control::Bye(Bye { reason: "CLIENT_EXIT".to_owned(), ..Bye::default() }));
    assert!(c.effects.iter().any(|e| matches!(e, Effect::Lend(a) if a == "history")));
    assert!(c.written.ends_with("what came before goodbye"), "everything sent before goodbye is shown");
    c.written.clear();
    c.on(Event::Take);
    assert!(c.core.handed());
    assert!(
        c.written.contains("\x1b[?1000l")
            && c.written.contains("\x1b[?1049l")
            && c.written.ends_with("\x1b[?1049h\x1b[H\x1b[2J")
    );
    c.written.clear();
    c.on(Event::LendDone);
    assert!(c.written.starts_with("\x1b[?1049l"));
    assert!(c.effects.iter().any(|e| matches!(e, Effect::RawAgain)));
    c.input("\x1b[24;1R");
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["flags"]["sameScreen"], true);
}

#[test]
fn a_terminal_gone_before_the_pager_starts_is_not_lent_and_detaching_meanwhile_waits_for_it() {
    let mut c = Client::live(AttachFlags::default());
    c.input("\x1ch");
    c.advance(3000);
    assert!(c.effects.iter().any(|e| matches!(e, Effect::Lend(_))), "a server that never says goodbye");
    c.on(Event::Terminate);
    c.on(Event::Take);
    assert!(!c.core.handed());
    assert!(c.core.done());
}

/// A client of release `r1`, live, whose server was of the release `first`.
fn of_release_1(first: Option<&str>) -> Client {
    let mut c = Client::of_release(Some("r1"));
    c.joins(first, 200);
    c
}

/// A client that takes another's place, found as any is.
fn successor() -> Option<Successor> {
    find(&["sh", "-c", r#"echo '{"bin":"true","spec":{"name":"a"}}'"#].map(str::to_owned))
}

fn asked(c: &Client) -> Vec<&[String]> {
    c.effects.iter().filter_map(|e| if let Effect::FindSuccessor(argv) = e { Some(&argv[..]) } else { None }).collect()
}

fn replaces(c: &Client) -> bool {
    c.effects.iter().any(|e| matches!(e, Effect::Replace(_)))
}

impl Client {
    fn of_release(release: Option<&str>) -> Self {
        let mut c = Self::keyed(AttachFlags::default(), false, false, None, &Config::default());
        c.core = Attach::new(Options { release: release.map(str::to_owned), ..c.options.clone() });
        c.on(Event::Start);
        c
    }

    /// It is asked to connect after `ms`, and joins a server of this release.
    fn joins(&mut self, release: Option<&str>, ms: u64) {
        self.advance(ms);
        self.input("\x1b[5;1R");
        self.on(Event::Connected(&Identity::default()));
        let client = release.map(|r| serde_json::json!({ "release": r, "argv": ["ccs", r] }));
        let extra = client.into_iter().map(|c| ("client".to_owned(), c)).collect();
        self.control(Control::Welcome(Welcome { extra, ..welcome() }));
        self.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
        self.control(Control::SnapshotEnd);
    }
}

#[test]
fn a_client_gives_way_to_the_one_of_the_release_its_session_goes_on_under() {
    let mut c = of_release_1(Some("r1"));
    let hello = c.sent().into_iter().find(|s| is_t(s, "HELLO")).unwrap();
    let Sent::Control(hello) = hello else { panic!("{hello:?}") };
    assert_eq!(hello["release"], "r1");
    c.on(Event::Lost);
    c.joins(Some("r2"), 500);
    assert_eq!(asked(&c), [["ccs", "r2"]], "how that one attaches");
    c.sent();
    c.output("\x1b[?1049h\x1b[?2004h");
    c.on(Event::Successor(successor()));
    let sent = c.sent();
    let Sent::Control(detach) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!((&detach["t"], &detach["drain"]), (&serde_json::json!("DETACH"), &serde_json::json!(true)));
    assert!(matches!(c.effects.last(), Some(Effect::Reading(false))), "what is typed now is for the next one");
    c.output("what came before goodbye");
    assert!(!replaces(&c));
    c.written.clear();
    c.control(Control::Bye(Bye { reason: "USER".to_owned(), ..Bye::default() }));
    assert!(replaces(&c) && !c.core.done());
    assert!(c.written.contains("\x1b[?2004l") && c.written.contains("\x1b[?1049l"), "{:?}", c.written);
    assert!(!c.written.contains("\x1b[?1049h"), "nothing else is drawn meanwhile");

    // it did not take it: this one goes on, over the screen it left, and does not try again
    c.on(Event::LendDone);
    assert!(c.effects.iter().rev().any(|e| matches!(e, Effect::Reading(true))));
    c.input("\x1b[5;1R");
    c.on(Event::Connected(&Identity::default()));
    let hello = c.sent().into_iter().find(|s| is_t(s, "HELLO")).unwrap();
    assert!(matches!(&hello, Sent::Control(h) if h["flags"]["sameScreen"] == true), "{hello:?}");
    c.effects.clear();
    c.joins(Some("r2"), 0);
    assert!(asked(&c).is_empty() && !replaces(&c));
}

#[test]
fn a_client_stays_where_its_server_is_the_one_it_was_or_of_its_own_release_or_says_nothing() {
    for (first, then, asks) in [
        (Some("r2"), Some("r2"), false), // newer than its server, which came back after a crash
        (Some("r0"), Some("r1"), false),
        (Some("r1"), None, false),
        (None, Some("r1"), false),
        (None, Some("r2"), true),
    ] {
        let mut c = of_release_1(first);
        assert!(asked(&c).is_empty(), "a first server is no reason, whatever it is of");
        c.on(Event::Lost);
        c.joins(then, 500);
        assert_eq!(!asked(&c).is_empty(), asks, "{first:?} then {then:?}");
        c.on(Event::Successor(None));
        assert!(!replaces(&c) && !c.sent().iter().any(|s| is_t(s, "DETACH")), "with none found it goes on");
    }
    let mut old = Client::of_release(None);
    old.joins(Some("r1"), 200);
    old.on(Event::Lost);
    old.joins(Some("r2"), 500);
    assert!(asked(&old).is_empty(), "nobody said what it is");
}

#[test]
fn a_client_gives_way_only_once_nothing_is_going_on() {
    let mut c = of_release_1(Some("r1"));
    c.on(Event::Lost);
    c.joins(Some("r2"), 500);
    c.sent();
    c.input("\x1c?"); // the help is open
    assert!(c.written.ends_with("Any key to go back."));
    c.on(Event::Successor(successor()));
    assert!(!c.sent().iter().any(|s| is_t(s, "DETACH")));
    c.input("\x1b"); // which may be the start of a key
    assert!(!c.sent().iter().any(|s| is_t(s, "DETACH")));
    c.advance(3000);
    assert!(c.sent().iter().any(|s| is_t(s, "DETACH")));
    c.on(Event::Terminate);
    assert!(c.core.done(), "leaving is leaving");
    c.on(Event::LendDone);
    assert!(c.core.done());
}

/// A client whose action has the terminal, on a server that has let it go.
fn lent() -> Client {
    let mut c = Client::live(AttachFlags::default());
    c.input("\x1ch");
    c.control(Control::Bye(Bye { reason: "USER".to_owned(), ..Bye::default() }));
    c.on(Event::Take);
    assert!(c.core.handed());
    c.written.clear();
    c.effects.clear();
    c
}

#[test]
fn an_action_can_have_the_terminal_go_on_to_another_sessions_client_below_what_this_one_leaves() {
    let goes_on = |c: &Client| c.effects.iter().any(|e| matches!(e, Effect::GoOn(next) if next.name() == "a"));
    let mut c = lent();
    c.on(Event::GoOn(successor().unwrap()));
    assert!(goes_on(&c) && !c.core.done());
    assert!(c.written.starts_with("\x1b[?1049l"), "the action's screen goes first: {:?}", c.written);
    assert!(c.written.ends_with(" · a from here ──\x1b[0m\r\n"), "{:?}", c.written);
    assert!(!c.effects.iter().any(|e| matches!(e, Effect::Reading(true))), "what is typed now is for that one");
    // it could not be started after all: this one joins its session again
    c.on(Event::LendDone);
    c.input("\x1b[5;1R");
    assert!(c.effects.iter().any(|e| matches!(e, Effect::Connect)));

    // this terminal was to leave meanwhile, and does
    let mut c = lent();
    c.on(Event::Terminate);
    c.on(Event::GoOn(successor().unwrap()));
    assert!(!goes_on(&c) && c.core.done());
}

#[test]
fn a_client_that_takes_anothers_place_goes_on_from_the_screen_it_left() {
    let mut c = Client::of_release(Some("r2"));
    c.core = Attach::new(Options { again: true, ..c.options.clone() });
    c.on(Event::Start);
    c.sent();
    c.joins(Some("r2"), 200);
    let hello = c.sent().into_iter().find(|s| is_t(s, "HELLO")).unwrap();
    assert!(matches!(&hello, Sent::Control(h) if h["flags"]["sameScreen"] == true), "{hello:?}");
}

/// The session's state with these terminals attached.
fn attached(ids: &[&str]) -> Control {
    let clients = ids.iter().map(|id| ClientInfo { id: (*id).to_owned(), ..ClientInfo::default() }).collect();
    Control::State(State { lifecycle: "RUNNING".to_owned(), clients, ..State::default() })
}

fn kicks(c: &Client) -> Vec<&str> {
    c.effects.iter().filter_map(|e| if let Effect::KickOthers(id) = e { Some(id.as_str()) } else { None }).collect()
}

#[test]
fn a_key_sends_every_other_terminal_away_and_none_when_there_is_no_other() {
    let mut c = Client::live(AttachFlags::default());
    c.control(attached(&["c1"]));
    c.input("\x1ck");
    assert!(kicks(&c).is_empty(), "nobody else is there");
    c.control(attached(&["c1", "c2", "c3"]));
    c.sent();
    c.input("\x1ck");
    assert_eq!(kicks(&c), ["c1"], "all but this one, by the id the server gave it");
    assert!(c.sent().is_empty(), "the program is sent none of it");
    // a server that started again calls this terminal something else
    c.control(Control::Welcome(Welcome { client_id: "c7".to_owned(), ..welcome() }));
    c.input("\x1ck");
    assert_eq!(kicks(&c), ["c1"], "not until it has joined");
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.input("\x1ck");
    assert_eq!(kicks(&c), ["c1", "c7"]);
}

#[test]
fn a_terminal_that_only_watches_sends_nobody_away() {
    let mut c = Client::live(AttachFlags { view: true, ..AttachFlags::default() });
    c.control(attached(&["c1", "c2"]));
    c.input("\x1ck");
    assert!(kicks(&c).is_empty(), "it has no say in who is there");
}

#[test]
fn when_the_others_could_not_be_sent_away_the_terminal_rings_and_says_why_as_it_leaves() {
    let mut c = Client::live(AttachFlags::default());
    c.written.clear();
    c.on(Event::KickFailed("UNSUPPORTED".to_owned()));
    assert_eq!(c.written, "\x07");
    c.on(Event::Terminate);
    let said = "nmux: warning KICK: the other terminals are still attached: UNSUPPORTED\r\n";
    assert_eq!(count(&c.written, said), 1, "{}", c.written);
}

const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l";
/// What a terminal answers once it has done all it was told.
const WELL: &str = "\x1b[0n";
const MOVED: &str = "\x1b[<35;10;5M";

impl Client {
    fn output(&mut self, s: &str) {
        self.on(Event::Frame(Frame::Output(s.as_bytes())));
    }

    /// Live on an 80 by 24 terminal with a bar of buttons on its last row, `shown` on the screen, and `Ctrl+\ b` for them.
    fn with_buttons(shown: &str) -> Self {
        let config = Config::from_value(&json!({ "keys": { "bindings": {
            "d": "detach", "b": "buttons", "k": "kick-others", "h": "history", "?": "help" } } }));
        let mut c = Self::keyed(AttachFlags::default(), true, false, None, &config);
        c.on(Event::Start);
        c.advance(200);
        c.input("\x1b[5;1R");
        c.on(Event::Connected(&Identity::default()));
        c.control(Control::Welcome(Welcome { bar: Some(true), buttons: Some(true), ..welcome() }));
        c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
        c.control(Control::SnapshotEnd);
        c.output(shown);
        c.control(attached(&["c1", "c2"]));
        c.sent();
        c.effects.clear();
        c.written.clear();
        c
    }

    /// The same, the buttons having the mouse: `detach` in columns 10 to 17, `kick-others` 19 to 26, `history` 28 to 35.
    fn pointing(shown: &str) -> Self {
        let mut c = Self::with_buttons(shown);
        c.input("\x1cb");
        assert_eq!(c.sent(), [pointer(true, None, false)]);
        assert_eq!(c.written, "", "not until there is something to click");
        c.control(buttons(&["detach", "kick-others", "history"]));
        assert_eq!(c.written, MOUSE_ON);
        c.written.clear();
        c
    }

    fn mouse(&mut self, button: u32, col: u32, row: u32, last: char) {
        self.input(&format!("\x1b[<{button};{col};{row}{last}"));
    }
}

/// Where the server says the buttons are.
fn buttons(actions: &[&str]) -> Control {
    let at = (10u32..).step_by(9);
    let button = |(a, from): (&&str, u32)| BarButton { action: (*a).to_owned(), from, to: from + 7 };
    Control::ButtonsAt { buttons: actions.iter().zip(at).map(button).collect() }
}

/// What the server is told of the mouse.
fn pointer(on: bool, at: Option<&str>, held: bool) -> Sent {
    let msg = Control::Buttons { on, at: at.map(str::to_owned), held: held.then_some(true) };
    Sent::Control(serde_json::to_value(&msg).unwrap())
}

/// How many bytes of output it said it had when it left.
fn received(c: &mut Client) -> Value {
    let Some(Effect::Drop(last)) = c.effects.iter_mut().find(|e| matches!(e, Effect::Drop(_))) else {
        panic!("dropped")
    };
    let bytes = last.pending().to_vec();
    let mut used = 0;
    let mut decoder = FrameDecoder::new();
    while let Some((frame, len)) = decoder.decode(&bytes[used..]).unwrap() {
        if let Frame::Control(m @ Control::Detach { .. }) = frame {
            return serde_json::to_value(&m).unwrap()["received"].clone();
        }
        used += len;
    }
    panic!("it did not say it was leaving")
}

#[test]
fn the_buttons_have_the_mouse_from_the_key_to_escape_and_the_session_goes_on_meanwhile() {
    let mut c = Client::pointing("prompt");
    c.output("later");
    assert_eq!(c.written, "later", "shown as it comes");
    c.input("ls\r\x1b[A");
    assert_eq!(c.sent(), [Sent::Input("ls\r\x1b[A".to_owned())], "typing is the program's");
    c.written.clear();
    c.input("\x1b");
    c.advance(40);
    assert_eq!(c.written, MOUSE_OFF);
    assert_eq!(c.sent(), [pointer(false, None, false)], "the program is not sent the key");
    c.input("\x1b");
    c.advance(40);
    assert_eq!(c.sent(), [Sent::Input("\x1b".to_owned())], "and has the next one");
}

#[test]
fn the_same_key_gives_the_mouse_back_and_so_does_a_click_above_the_bar() {
    for stop in ["\x1cb", "\x1b[<0;10;23M", "\x1b[27u"] {
        let mut c = Client::pointing("");
        c.input(stop);
        assert_eq!(c.written, MOUSE_OFF, "{stop:?}");
        assert_eq!(c.sent(), [pointer(false, None, false)]);
        c.input("\x1b[<0;10;23m");
        assert!(c.sent().is_empty(), "the rest of the click is nobody's");
    }
}

#[test]
fn the_server_hears_which_button_the_mouse_is_over_and_whether_it_is_held_and_only_when_that_changes() {
    let mut c = Client::pointing("");
    c.mouse(35, 10, 24, 'M');
    assert_eq!(c.sent(), [pointer(true, Some("detach"), false)]);
    c.mouse(35, 17, 24, 'M');
    assert!(c.sent().is_empty(), "the same button");
    c.mouse(35, 18, 24, 'M');
    assert_eq!(c.sent(), [pointer(true, None, false)], "between two");
    c.mouse(35, 19, 24, 'M');
    c.mouse(0, 19, 24, 'M');
    assert_eq!(c.sent(), [pointer(true, Some("kick-others"), false), pointer(true, Some("kick-others"), true)]);
    c.mouse(32, 10, 24, 'M');
    c.mouse(0, 10, 24, 'm');
    assert_eq!(
        c.sent(),
        [pointer(true, Some("detach"), false)],
        "dragged to another and let go of there, it is neither's click"
    );
    c.mouse(35, 10, 23, 'M');
    assert_eq!(c.sent(), [pointer(true, None, false)], "the row above is not the bar");
    for button in [1, 2, 64, 65, 128] {
        c.mouse(button, 10, 24, 'M');
        c.mouse(button, 10, 24, 'm');
    }
    c.mouse(0, 18, 24, 'M');
    c.mouse(0, 18, 24, 'm');
    assert!(c.sent().is_empty() && c.written.is_empty(), "nor does a slip between two buttons do anything");
}

#[test]
fn a_click_does_what_the_key_does_and_gives_the_mouse_back() {
    let mut c = Client::pointing("");
    c.input("\x1b[<0;20;24M\x1b[<0;20;24m\x1b[<35;30;24M");
    assert_eq!(kicks(&c), ["c1"]);
    assert_eq!(c.written, MOUSE_OFF);
    assert_eq!(c.sent(), [pointer(true, Some("kick-others"), true), pointer(false, None, false)]);
}

#[test]
fn the_key_for_the_buttons_pressed_while_the_terminal_is_joining_waits_until_it_has() {
    for (presses, on) in [(1, true), (2, false)] {
        let mut c = Client::with_buttons("");
        c.on(Event::Lost);
        c.advance(500);
        c.on(Event::Connected(&Identity::default()));
        c.sent();
        c.written.clear();
        for _ in 0..presses {
            c.input("\x1cb");
        }
        assert!(c.sent().is_empty() && c.written.is_empty(), "neither said nor refused yet");
        c.control(Control::Welcome(Welcome { bar: Some(true), buttons: Some(true), ..welcome() }));
        c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
        assert_eq!(c.sent(), []);
        c.control(Control::SnapshotEnd);
        let said = if on { vec![pointer(true, None, false)] } else { Vec::new() };
        assert_eq!(c.sent(), said, "{presses}");
    }
}

#[test]
fn a_button_that_goes_away_under_the_mouse_takes_its_click_with_it() {
    let mut c = Client::pointing("");
    c.mouse(0, 20, 24, 'M');
    c.control(buttons(&["detach", "history"]));
    c.sent();
    c.mouse(0, 20, 24, 'm');
    assert_eq!(c.sent(), [pointer(true, Some("history"), false)], "another is there now, and is not what was clicked");
    c.advance(2000);
    assert!(!c.effects.iter().any(|e| matches!(e, Effect::Lend(_))));
    c.control(buttons(&[]));
    assert_eq!(c.written, format!("{MOUSE_OFF}\x07"), "with none left there is nothing to click");
    assert_eq!(c.sent(), [pointer(false, None, false)]);
}

#[test]
fn a_program_that_has_the_mouse_has_it_back_after_the_buttons_and_does_not_take_it_from_them() {
    let mut c = Client::pointing("\x1b[?1002h\x1b[?1006h");
    c.mouse(0, 3, 3, 'm');
    assert!(c.sent().is_empty(), "it is told nothing of the mouse meanwhile");
    c.output("\x1b[?1003");
    assert_eq!(c.written, "\x1b[?1003", "nothing is written in the middle of a sequence");
    c.output("l\x1b[?1000hx");
    assert_eq!(c.written, format!("\x1b[?1003l\x1b[?1000hx{MOUSE_ON}"), "they have it still");
    c.output("y");
    assert!(c.written.ends_with('y'));
    c.written.clear();
    c.output("\x1b[?1000h\x1b[3");
    assert_eq!(c.written, "\x1b[?1000h\x1b[3", "another has begun");
    c.output("1m");
    assert_eq!(c.written, format!("\x1b[?1000h\x1b[31m{MOUSE_ON}"));
    c.written.clear();
    c.input("\x1cb");
    assert_eq!(c.written, format!("{MOUSE_OFF}\x1b[?1000h\x1b[?1006h"));
    c.sent();
    c.input("\x1b[<35;1;1M\x1b[<32;1;1M\x1b[<0;1;1M\x1b[<0;1;1m\x1b[<64;1;1M");
    assert_eq!(
        c.sent(),
        [Sent::Input("\x1b[<0;1;1M\x1b[<0;1;1m\x1b[<64;1;1M".to_owned())],
        "all but moves, which it did not ask for"
    );
}

#[test]
fn reports_of_the_mouse_still_on_their_way_when_it_is_given_back_are_nobodys() {
    let mut c = Client::with_buttons("");
    c.input(MOVED);
    assert_eq!(c.sent(), [Sent::Input(MOVED.to_owned())], "input is not looked into before the buttons had the mouse");
    let mut c = Client::pointing("");
    c.input(&format!("\x1cb{MOVED}a{MOVED}"));
    assert_eq!(c.sent(), [pointer(false, None, false), Sent::Input("a".to_owned())]);
    c.input(&format!("{MOVED}a{MOVED}"));
    assert_eq!(c.sent(), [Sent::Input("a".to_owned())]);
    // help is closed by any key, which they are not
    c.input("\x1c?");
    c.written.clear();
    c.input(MOVED);
    assert_eq!(c.written, "");
    c.input("x");
    assert_eq!(c.written, "\x1b[?1049l");
}

#[test]
fn detaching_with_a_click_waits_until_the_terminal_has_stopped_reporting_the_mouse() {
    let mut c = Client::pointing("12345");
    c.input("\x1b[<0;12;24M\x1b[<0;12;24m");
    assert_eq!(c.written, format!("{MOUSE_OFF}\x1b[5n"));
    c.output("678");
    c.input(&format!("{MOVED}\x1b[<0;12;24M\x1b[<0;12;24m"));
    assert!(!c.core.done(), "a shell would have been typed that");
    c.input(&format!("{MOVED}{WELL}"));
    assert!(c.core.done());
    assert_eq!(received(&mut c), 8, "it has all it was sent, so that it can come back to the same place");
    assert!(c.written.contains("detached from s"));

    let mut c = Client::pointing("");
    c.input("\x1b[<0;12;24M\x1b[<0;12;24m");
    c.advance(999);
    assert!(!c.core.done());
    c.advance(1);
    assert!(c.core.done(), "a terminal that never says is not waited for long");
}

#[test]
fn an_action_that_is_clicked_is_lent_the_terminal_as_by_its_key() {
    for choose in ["\x1b[<0;30;24M\x1b[<0;30;24m", "\x1ch"] {
        let mut c = Client::pointing("");
        c.input(choose);
        assert!(!c.sent().iter().any(|s| is_t(s, "DETACH")), "not yet");
        c.input(WELL);
        assert!(c.sent().iter().any(|s| is_t(s, "DETACH")));
        c.control(Control::Bye(Bye::default()));
        assert!(c.effects.iter().any(|e| matches!(e, Effect::Lend(a) if a == "history")), "{choose:?}");
    }
}

#[test]
fn with_no_bar_of_buttons_the_key_rings() {
    let mut c = Client::with_buttons("");
    c.control(Control::Welcome(Welcome { bar: Some(true), ..welcome() }));
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    c.sent();
    c.input("\x1cb");
    assert_eq!((c.sent().len(), c.written.as_str()), (0, "\x07"), "a server from before there were any");
    let mut c = Client::with_buttons("");
    c.on(Event::Resized { cols: 80, rows: 5 });
    c.written.clear();
    c.sent();
    c.input("\x1cb");
    assert_eq!((c.sent().len(), c.written.as_str()), (0, "\x07"), "a terminal too short for the bar");
}

#[test]
fn a_session_lost_or_a_terminal_too_small_takes_the_mouse_from_the_buttons() {
    let mut c = Client::pointing("");
    c.input("\x1b[<0;12;24M\x1b[<0;12;24m");
    c.on(Event::Lost);
    assert!(c.written.contains(MOUSE_OFF));
    c.advance(1000);
    assert!(!c.core.done(), "nothing is left of what was clicked");

    let mut c = Client::pointing("");
    c.on(Event::Resized { cols: 80, rows: 5 });
    assert!(c.written.contains(MOUSE_OFF));

    let mut c = Client::pointing("");
    let need = Some(Size { cols: 100, rows: 1 });
    c.control(Control::Bye(Bye { reason: "BELOW_FLOOR".to_owned(), need, ..Bye::default() }));
    assert!(c.written.contains("\x1b[?1003l"));
    c.written.clear();
    c.input("\x1b[<0;12;24M\x1b[<0;12;24m\x1cb");
    assert_eq!(c.written, "\x07");
}

#[test]
fn leaving_says_so_in_one_dim_line_and_puts_the_terminal_back() {
    let mut c = Client::live(AttachFlags::default());
    c.on(Event::Frame(Frame::Output(b"\x1b[?1049h\x1b[>1u")));
    c.control(Control::Notice { level: "warn".to_owned(), code: "X".to_owned(), text: "careful".to_owned() });
    c.control(Control::Notice { level: "warn".to_owned(), code: "X".to_owned(), text: "again".to_owned() });
    c.sent();
    c.on(Event::Terminate);
    let Some(Effect::Drop(last)) = c.effects.iter_mut().find(|e| matches!(e, Effect::Drop(_))) else {
        panic!("dropped")
    };
    let pending = last.pending().to_vec();
    let (frame, _) = FrameDecoder::new().decode(&pending).unwrap().unwrap();
    let Frame::Control(detach) = frame else { panic!("{frame:?}") };
    assert_eq!(
        serde_json::to_value(&detach).unwrap(),
        serde_json::json!({ "t": "DETACH", "received": 13 }),
        "the last thing it sends"
    );
    assert!(c.written.contains("\x1b[<u\x1b[?1049l\x1b[24;1H\r\n"), "off the screen it was pushed on");
    assert!(c.written.contains("\x1b[2m── nmux · detached from s 00:00 · still running · nmux a s ──\x1b[0m\r\n"));
    assert_eq!(count(&c.written, "nmux: warning X: careful\r\n"), 1, "{}", c.written);
    assert!(!c.written.contains("again"));
    assert!(matches!(c.effects.last(), Some(Effect::Exit(0))));
}

#[test]
fn how_a_session_lets_a_terminal_go_is_what_its_last_line_says() {
    let bye = |reason: &str, f: fn(&mut Bye)| {
        let mut c = Client::live(AttachFlags::default());
        let mut b = Bye { reason: reason.to_owned(), ..Bye::default() };
        f(&mut b);
        c.control(Control::Bye(b));
        let exit = c.effects.iter().find_map(|e| if let Effect::Exit(code) = e { Some(*code) } else { None });
        (c.written, exit)
    };
    let (w, exit) = bye("KICKED", |b| b.by = Some("nmux kick".to_owned()));
    assert!(w.contains("detached from s 00:00 by nmux kick · still running · nmux a s"));
    assert_eq!(exit, Some(0));
    let (w, _) = bye("SESSION_ENDING", |b| b.ended = Some(Value::from(3)));
    assert!(w.contains("── nmux · s ended 00:00 (exit 3) ──"), "{w}");
    let (w, _) = bye("SESSION_ENDING", |b| b.ended = Some(Value::from(0)));
    assert!(w.contains("── nmux · s ended 00:00 ──"), "{w}");
    let (w, _) = bye("CLIENT_EXIT", |b| b.text = "first\nsecond".to_owned());
    assert!(w.contains("the session keeps running ──\x1b[0m\r\nfirst\r\nsecond\r\n"), "{w:?}");
    let (w, exit) = bye("SOMETHING_ELSE", |_| {});
    assert!(w.contains("── nmux · s ended 00:00 (something else) ──"));
    assert_eq!(exit, Some(0));
    let (_, exit) = bye("RESTARTING", |b| b.auto_rejoin = true);
    assert_eq!(exit, None, "it comes back by itself");
}

#[test]
fn a_server_that_falls_silent_is_left_and_joined_again() {
    let mut c = Client::live(AttachFlags::default());
    for _ in 0..15 {
        c.advance(1000);
    }
    assert_eq!(c.connects(), 1);
    c.advance(1000);
    assert!(c.effects.iter().any(|e| matches!(e, Effect::Drop(_))), "fifteen seconds and more of nothing");
    assert!(c.written.contains("\x1b]0;nmux: reconnecting…\x07"));
}

#[test]
fn input_typed_while_joining_waits_for_the_join_and_pings_are_answered() {
    let mut c = Client::connected(AttachFlags::default());
    c.input("ls\r");
    c.control(Control::Ping { seq: 4 });
    c.control(Control::SnapshotBegin { lines: 0, truncated_before: None });
    c.control(Control::SnapshotEnd);
    let sent = c.sent();
    assert!(is_t(&sent[1], "PONG"), "{sent:?}");
    assert_eq!(sent[2], Sent::Input("ls\r".to_owned()));
    c.input("\x1c\x1c");
    assert_eq!(c.sent(), [Sent::Input("\x1c".to_owned())], "the leader twice is one, for the program");
}

#[test]
fn a_terminal_is_given_the_programs_clipboard_writes_only_where_its_configuration_asks_for_them() {
    let clipboard =
        |osc52: Value| Config::from_value(&serde_json::json!({ "clients": { "osc52": osc52 } })).clipboard();
    assert_eq!(Config::default().clipboard(), None);
    assert_eq!(clipboard("last-typist".into()), Some("last-typist".to_owned()));
    assert_eq!(clipboard("all".into()), Some("all".to_owned()));
    for off in ["none", "everyone", ""] {
        assert_eq!(clipboard(off.into()), None, "{off}");
    }
    assert_eq!(clipboard(true.into()), None);

    let mut c = Client::taking(AttachFlags::default(), false, Some("last-typist"));
    c.on(Event::Start);
    c.advance(200);
    c.input("\x1b[5;1R");
    c.on(Event::Connected(&Identity::default()));
    let sent = c.sent();
    let Sent::Control(hello) = &sent[0] else { panic!("{sent:?}") };
    assert_eq!(hello["clipboard"], "last-typist");
}
