//! `test/unit/keytable.test.js`: what a key means to the client, and the alternate screen as the output says it.

use nmux_client::config::Config;
use nmux_client::keytable::{Action, KeySpec, KeyTable};
use nmux_client::terminal::AltTracker;
use nmux_vt::InputKind;

const LEADER: &str = "\x1c";

fn table() -> KeyTable {
    KeyTable::new(Config::default().keys())
}

fn key(k: &mut KeyTable, seq: &str) -> Action {
    k.action_for(InputKind::Seq, seq)
}

fn named(a: &str) -> Action {
    Action::Named(a.to_owned())
}

#[test]
fn every_key_belongs_to_the_program_ctrl_c_ctrl_z_and_ctrl_d_included() {
    let mut k = table();
    for seq in ["\x03", "\x04", "\x1a", "a", "\r", "\x1b[A"] {
        assert_eq!(key(&mut k, seq), Action::Program, "{seq:?}");
    }
}

#[test]
fn the_leader_then_a_binding() {
    let mut k = table();
    assert_eq!(key(&mut k, LEADER), Action::Ignore);
    assert_eq!(key(&mut k, "d"), named("detach"));
    assert_eq!(key(&mut k, "d"), Action::Program, "only the key right after it");
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, "c"), named("clients"));
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, "k"), named("kick-others"));
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, "?"), named("help"));
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, "h"), named("history"));
}

#[test]
fn the_leader_twice_sends_one_to_the_program() {
    let mut k = table();
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, LEADER), Action::Literal);
    assert_eq!(key(&mut k, "d"), Action::Program);
}

#[test]
fn a_key_with_no_binding_after_the_leader_goes_nowhere() {
    let mut k = table();
    key(&mut k, LEADER);
    assert_eq!(key(&mut k, "q"), Action::Ignore);
    assert_eq!(key(&mut k, "q"), Action::Program);
}

#[test]
fn the_leader_in_the_encodings_other_terminals_use_for_it() {
    for seq in ["\x1b[92;5u", "\x1b[27;5;92~"] {
        let mut k = table();
        assert_eq!(key(&mut k, seq), Action::Ignore, "{seq:?}");
        assert_eq!(key(&mut k, "d"), named("detach"), "{seq:?}");
    }
}

#[test]
fn the_leaders_own_key_up_does_not_count_as_the_next_key() {
    let mut k = table();
    key(&mut k, "\x1b[92;5u");
    assert_eq!(key(&mut k, "\x1b[92;5:3u"), Action::Ignore);
    assert_eq!(key(&mut k, "d"), named("detach"));
}

#[test]
fn a_paste_right_after_the_leader_is_the_programs() {
    let mut k = table();
    key(&mut k, LEADER);
    assert_eq!(k.action_for(InputKind::PasteStart, ""), Action::Program);
    assert_eq!(key(&mut k, "d"), Action::Program);
}

#[test]
fn direct_keys_act_at_once_with_no_leader() {
    let spec = KeySpec {
        leader: None,
        bindings: Vec::new(),
        direct: vec![("C-z".to_owned(), "detach".to_owned()), ("C-\\".to_owned(), "detach".to_owned())],
        mac_option: false,
    };
    let mut k = KeyTable::new(spec);
    assert_eq!(key(&mut k, "\x1a"), named("detach"));
    assert_eq!(key(&mut k, LEADER), named("detach"));
    assert_eq!(key(&mut k, "\x03"), Action::Program);
    assert!(KeyTable::is_interrupt(InputKind::Seq, "\x03"));
    assert!(!KeyTable::is_interrupt(InputKind::Seq, "a"));
}

#[test]
fn an_alt_key_is_m_and_not_the_key_alone_however_the_terminal_writes_it() {
    let pairs = |p: &[(&str, &str)]| p.iter().map(|(k, a)| ((*k).to_owned(), (*a).to_owned())).collect();
    let spec = KeySpec {
        leader: None,
        bindings: Vec::new(),
        direct: pairs(&[("M-g", "draft"), ("C-M-g", "both")]),
        mac_option: false,
    };
    let mut k = KeyTable::new(spec);
    for seq in ["\x1bg", "\x1bG", "\x1b[103;3u"] {
        assert_eq!(key(&mut k, seq), named("draft"), "{seq:?}");
    }
    assert_eq!(key(&mut k, "\x1b[103;7u"), named("both"));
    assert_eq!(key(&mut k, "g"), Action::Program);
    assert_eq!(key(&mut k, "\x07"), Action::Program);
    let mut led = KeyTable::new(KeySpec {
        leader: Some("C-\\".to_owned()),
        bindings: pairs(&[("g", "g")]),
        ..KeySpec::default()
    });
    key(&mut led, LEADER);
    assert_eq!(key(&mut led, "\x1bg"), Action::Ignore, "Alt+G after the leader is not g");
}

#[test]
fn what_a_macs_option_key_types_with_a_letter_is_alt_and_the_letter_where_that_is_bound() {
    let config = Config::from_value(
        &serde_json::from_str(r#"{"keys":{"direct":{"M-g":"draft","M-e":"compose","M-r":"read","M-a":"whole"}}}"#)
            .unwrap(),
    );
    let mut k = KeyTable::new(config.keys());
    assert!(k.spec().mac_option, "on unless the configuration says otherwise");
    for (seq, action) in [("©", "draft"), ("®", "read"), ("å", "whole"), ("´", "compose"), ("\x1be", "compose")] {
        assert_eq!(key(&mut k, seq), named(action), "{seq:?}");
    }
    for seq in ["π", "†", "Å", "é", "g", "中"] {
        assert_eq!(key(&mut k, seq), Action::Program, "{seq:?} is no bound key's");
    }
    let off =
        Config::from_value(&serde_json::from_str(r#"{"keys":{"direct":{"M-g":"draft"},"macOption":false}}"#).unwrap());
    let mut k = KeyTable::new(off.keys());
    assert_eq!(key(&mut k, "©"), Action::Program);
    assert_eq!(key(&mut k, "\x1bg"), named("draft"));
}

#[test]
fn the_alternate_screen_is_read_from_the_bytes_split_however_they_arrive() {
    let mut t = AltTracker::default();
    t.feed(b"text\x1b[?10");
    assert!(!t.alt);
    t.feed(b"49hmore");
    assert!(t.alt);
    t.feed(b"\x1b[?25l\x1b[?1;1047l");
    assert!(!t.alt);
    t.feed(b"\x1b[?47h");
    assert!(t.alt);
    t.feed(b"\x1bc");
    assert!(!t.alt, "a reset leaves it");
}

#[test]
fn the_configuration_names_the_keys_and_its_file_replaces_a_section_at_a_time() {
    let dir = std::env::temp_dir().join(format!("nmux-keys-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.json");
    std::fs::write(
        &file,
        r#"{"keys":{"leader":"C-a","bindings":{"x":"detach","1":"help"}},"size":{"defaultCols":99}}"#,
    )
    .unwrap();
    let config = Config::load(Some(&file));
    let keys = config.keys();
    assert_eq!(keys.leader.as_deref(), Some("C-a"));
    assert_eq!(
        keys.bindings,
        [("1".to_owned(), "help".to_owned()), ("x".to_owned(), "detach".to_owned())],
        "as Object.entries lists them"
    );
    assert_eq!(config.count("size", "defaultCols"), 99);
    assert_eq!(config.count("size", "defaultRows"), 40, "the rest of the section is the default's");
    std::fs::write(&file, "not json").unwrap();
    assert_eq!(Config::load(Some(&file)).keys(), Config::default().keys(), "a broken file stops nothing");
    std::fs::remove_dir_all(&dir).unwrap();
}
