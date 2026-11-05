//! `test/unit/input-policy.test.js`: the router with a managed session's controller.

use nmux_io::Time;
use nmux_server::config::InputConfig;
use nmux_server::input::router::{Ctx, Event, GateEffect, Policy, Router, Writer};
use nmux_server::output::Scheme;
use nmux_server::session::controller::Controller;
use nmux_server::spec::{GuardSpec, Managed};
use nmux_vt::InputToken;
use nmux_vt::keys::KeyClass;
use nmux_wire::Colors;

/// The controller, with its guard's offers recorded instead of written.
struct Recorded {
    c: Controller,
    offers: Vec<(KeyClass, String)>,
    client: String,
}

impl Policy for Recorded {
    fn detach_keys(&self) -> &[KeyClass] {
        self.c.detach_keys()
    }
    fn gate_effect(&self, gate: &str, allow_gated: bool) -> GateEffect {
        self.c.gate_effect(gate, allow_gated)
    }
    fn guards_key(&self, class: KeyClass) -> bool {
        self.c.guards_key(class)
    }
    fn offer_signal_key(&mut self, class: KeyClass, _now: Time, _w: &mut dyn Writer) -> bool {
        self.offers.push((class, self.client.clone()));
        true
    }
    fn on_paste(&mut self) {
        self.c.on_paste();
    }
    fn on_forwarded(&mut self, client: &str, tok: &InputToken<'_>, total: u64) {
        self.c.on_forwarded(client, tok, total);
    }
}

#[derive(Default)]
struct Holder {
    writes: Vec<(Vec<u8>, bool)>,
    total: u64,
}

impl Writer for Holder {
    fn write(&mut self, bytes: &[u8], lone_esc: bool, _watch: bool) -> u32 {
        self.writes.push((bytes.to_vec(), lone_esc));
        self.total += bytes.len() as u64;
        0
    }
    fn total(&self) -> u64 {
        self.total
    }
}

struct Setup {
    r: Router,
    policy: Recorded,
    holder: Holder,
    gates: Vec<String>,
    now: Time,
    scheme: Scheme,
    scheme_wanted: bool,
}

impl Setup {
    fn new(gates: &[&str], allow_gated: bool) -> Self {
        let managed = Managed {
            stays: true,
            detach_keys: vec!["Z".into(), "Q".into()],
            forward_focus: Some(false),
            guards: vec![GuardSpec { keys: vec!["C".into(), "D".into()], margin_ms: 1000, code: None }],
            ..Managed::default()
        };
        let mut c = Controller::new(Some(managed));
        c.set_gate("SETUP", Some(GateEffect::Drop), true, true, 0);
        c.set_gate("COOKED", Some(GateEffect::Filter), false, false, 0);
        c.set_gate("SUSPENDED", Some(GateEffect::Drop), false, true, 0);
        let mut r = Router::new(InputConfig::default());
        r.add_client("A", allow_gated);
        r.add_client("B", allow_gated);
        Self {
            r,
            policy: Recorded { c, offers: Vec::new(), client: String::new() },
            holder: Holder::default(),
            gates: gates.iter().map(|g| (*g).to_owned()).collect(),
            now: Time::ZERO,
            scheme: Scheme::default(),
            scheme_wanted: false,
        }
    }

    fn input(&mut self, client: &str, s: &str) {
        client.clone_into(&mut self.policy.client);
        let mut cx = Ctx {
            gates: &self.gates,
            policy: &mut self.policy,
            writer: &mut self.holder,
            focus_wanted: false,
            scheme: &mut self.scheme,
            scheme_wanted: self.scheme_wanted,
        };
        self.r.on_input(client, s.as_bytes(), self.now, &mut cx);
    }

    fn tick(&mut self, ms: u64) {
        self.now = self.now.after(ms);
        let mut cx = Ctx {
            gates: &self.gates,
            policy: &mut self.policy,
            writer: &mut self.holder,
            focus_wanted: false,
            scheme: &mut self.scheme,
            scheme_wanted: self.scheme_wanted,
        };
        self.r.on_time(self.now, &mut cx);
    }

    fn remove(&mut self, client: &str) {
        let mut cx = Ctx {
            gates: &self.gates,
            policy: &mut self.policy,
            writer: &mut self.holder,
            focus_wanted: false,
            scheme: &mut self.scheme,
            scheme_wanted: self.scheme_wanted,
        };
        self.r.remove_client(client, self.now, &mut cx);
    }

    fn bytes(&self) -> String {
        self.holder.writes.iter().map(|(b, _)| String::from_utf8_lossy(b).into_owned()).collect()
    }

    fn detached(&self) -> Vec<String> {
        self.r.events.iter().filter_map(|e| if let Event::Detach(c) = e { Some(c.clone()) } else { None }).collect()
    }

    fn notices(&self) -> Vec<(Option<String>, &'static str)> {
        self.r
            .events
            .iter()
            .filter_map(|e| if let Event::Notice(c, _, code) = e { Some((c.clone(), *code)) } else { None })
            .collect()
    }
}

#[test]
fn every_form_of_ctrl_z_detaches_the_client_and_is_never_forwarded() {
    for z in [
        "\x1a",
        "\x1b[122;5u",
        "\x1b[90;5u",
        "\x1b[90;6u",
        "\x1b[122;6u",
        "\x1b[1103::122;5u",
        "\x1b[27;5;122~",
        "\x1b[27;6;90~",
        "\x1b[90;44;26;1;8;1_",
        "\x1b[0;0;26;1_",
        "\x1b[18;0;26;0;0;1_",
        "\x1b[90;44;0;1;8;1_",
        "\x1c",
        "\x1b[92;5u",
    ] {
        let mut s = Setup::new(&[], false);
        s.input("A", z);
        assert_eq!(s.detached(), ["A"], "{z:?}");
        assert_eq!(s.bytes(), "", "{z:?}");
    }
}

#[test]
fn ctrl_z_release_and_repeat_events_are_swallowed_for_500_ms() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b[122;5u");
    s.input("A", "\x1b[122;5:3u");
    assert_eq!(s.bytes(), "");
    s.tick(500);
    s.input("A", "x");
    assert_eq!(s.bytes(), "x");
}

#[test]
fn ctrl_c_and_ctrl_d_go_to_the_guard_once_never_straight_to_the_holder() {
    for (form, class) in [
        ("\x03", KeyClass::C),
        ("\x1b[99;5u", KeyClass::C),
        ("\x1b[27;6;67~", KeyClass::C),
        ("\x04", KeyClass::D),
        ("\x1b[100;5u", KeyClass::D),
        ("\x1b[67;46;3;1;8;2_", KeyClass::C), // a win32 repeat of 2 is one press
    ] {
        let mut s = Setup::new(&[], false);
        s.input("A", form);
        assert_eq!(s.policy.offers, [(class, "A".to_owned())], "{form:?}");
        assert_eq!(s.bytes(), "", "{form:?}");
    }
}

#[test]
fn a_kitty_key_release_of_ctrl_c_is_not_a_second_press() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b[99;5u\x1b[99;5:3u");
    assert_eq!(s.policy.offers, [(KeyClass::C, "A".to_owned())]);
    assert_eq!(s.bytes(), "\x1b[99;5:3u", "the program asked for releases");
}

#[test]
fn ignored_signal_forms_reply_shaped_input_and_focus_reports_are_dropped() {
    let mut s = Setup::new(&[], false);
    for x in [
        "\x1b\x1a",
        "\x1b\x03",
        "\x1b[?1;2c",
        "\x1b[>0;276;0c",
        "\x1b[?2026;2$y",
        "\x1b[12;40R",
        "\x1b[0n",
        "\x1bP>|xterm\x1b\\",
        "\x1b]11;rgb:ffff/ffff/ffff\x07",
        "\x1b[?997;1n",
        "\x1b[?0u",
        "\x1b[?13u",
        "\x1b[I",
        "\x1b[O",
    ] {
        s.input("A", x);
    }
    assert_eq!(s.bytes(), "");
    assert_eq!(s.policy.offers, []);
}

#[test]
fn a_terminal_saying_its_colours_or_a_new_colour_scheme_is_heard_by_the_session_and_never_typed() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b]10;rgb:0/0/0\x07");
    s.input("A", "\x1b[?997;1n");
    s.input("B", "\x1b[?997;2n");
    s.input("A", "\x1b[?997;1n");
    assert_eq!(s.bytes(), "", "none of it is the program's: it has not asked");
    s.input("A", "\x1b[?997;2n");
    let colors = |fg: Option<&str>, bg: Option<&str>| Colors { fg: fg.map(str::to_owned), bg: bg.map(str::to_owned) };
    assert_eq!(
        s.r.events,
        [
            Event::Colors("A".into(), colors(None, Some("rgb:ffff/ffff/ffff"))),
            Event::Colors("A".into(), colors(Some("rgb:0/0/0"), None)),
            Event::SchemeChanged("A".into()),
        ],
        "a terminal's first report is where it starts, and only a change after it is one"
    );
}

#[test]
fn ordinary_keys_go_through_as_they_are_and_a_lone_esc_after_40_ms() {
    let mut s = Setup::new(&[], false);
    s.input("A", "hi\x1b[A\r");
    assert_eq!(s.bytes(), "hi\x1b[A\r");
    s.input("B", "\x1b");
    assert_eq!(s.holder.writes.len(), 4, "the ESC is held");
    s.tick(40);
    assert_eq!(s.holder.writes.last(), Some(&(b"\x1b".to_vec(), true)));
}

#[test]
fn gates_drop_filter_or_let_through() {
    let mut s = Setup::new(&["SETUP"], false);
    s.input("A", "x\r");
    assert_eq!(s.bytes(), "");
    let mut s = Setup::new(&["SETUP"], true);
    s.input("A", "\r");
    assert_eq!(s.bytes(), "\r");
    for g in ["SUSPENDED", "EXITED", "STOPPING"] {
        let mut s = Setup::new(&[g], false);
        s.input("A", "abc\r\x03");
        assert_eq!(s.bytes(), "", "{g}");
        assert_eq!(s.policy.offers, [], "{g}");
    }
    let mut s = Setup::new(&["COOKED"], false);
    s.input("A", "ok\x11\x13\x03\x04");
    assert_eq!(s.bytes(), "ok");
    assert_eq!(s.policy.offers, []);
}

#[test]
fn a_paste_goes_through_whole_and_others_wait_for_its_end() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b[200~ab\x1acd");
    s.input("B", "Z");
    assert_eq!(s.bytes(), "\x1b[200~ab\x1acd");
    s.input("A", "\x1b[201~");
    assert_eq!(s.bytes(), "\x1b[200~ab\x1acd\x1b[201~Z");
    assert_eq!(s.detached(), Vec::<String>::new());
}

#[test]
fn an_idle_paste_is_closed_after_1_5_s_and_held_keys_go_on() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b[200~xyz");
    s.input("B", "q");
    s.tick(1500);
    assert_eq!(s.bytes(), "\x1b[200~xyz\x1b[201~q");
}

#[test]
fn a_client_that_leaves_in_the_middle_of_a_paste_has_it_closed() {
    let mut s = Setup::new(&[], false);
    s.input("A", "\x1b[200~xyz");
    s.remove("A");
    assert_eq!(s.bytes(), "\x1b[200~xyz\x1b[201~");
}

#[test]
fn an_overflow_closes_input_for_a_second_and_a_lost_esc_is_told_to_its_typist() {
    let mut s = Setup::new(&[], false);
    s.r.on_write_overflow(s.now);
    s.input("A", "lost");
    assert_eq!(s.bytes(), "");
    assert_eq!(s.notices(), [(None, "INPUT_DROPPED")]);
    s.tick(1000);
    s.input("A", "k");
    s.input("B", "\x1b");
    s.tick(40);
    s.r.on_esc_hold_expired();
    assert_eq!(s.bytes(), "k\x1b");
    assert_eq!(s.notices().last(), Some(&(Some("B".to_owned()), "ESC_HOLD_EXPIRED")));
}

#[test]
fn forwarded_keys_make_the_last_line_with_the_session_byte_total() {
    let mut s = Setup::new(&[], false);
    s.input("A", "/exit\r");
    let total = s.holder.total;
    let line = s.policy.c.remote.as_mut().unwrap().last_line.take(total).unwrap();
    assert_eq!((line.client.as_str(), line.text.as_str()), ("A", "/exit"));
}

#[test]
fn input_said_to_be_whole_has_its_lone_esc_typed_at_once() {
    let mut s = Setup::new(&[], false);
    s.input("B", "\x1b");
    let mut cx = Ctx {
        gates: &s.gates,
        policy: &mut s.policy,
        writer: &mut s.holder,
        focus_wanted: false,
        scheme: &mut s.scheme,
        scheme_wanted: s.scheme_wanted,
    };
    s.r.flush("B", s.now, &mut cx);
    assert_eq!(s.holder.writes, [(b"\x1b".to_vec(), true)]);
    assert_eq!(s.r.deadline(), None);
}

#[test]
fn a_client_that_leaves_with_a_lone_esc_held_takes_it_along_and_leaves_nothing_waiting() {
    // `plain-session.test.js`: a control connection that typed something leaves nothing behind in the router. What it
    // held goes with it, as Node's tokenizer's close() lets it go: only a paste it opened is closed.
    let mut s = Setup::new(&[], false);
    s.input("B", "\x1b");
    assert!(s.r.deadline().is_some(), "the ESC is held");
    s.remove("B");
    assert_eq!(s.r.deadline(), None);
    s.tick(1000);
    s.input("A", "x");
    assert_eq!(s.bytes(), "x");
}
