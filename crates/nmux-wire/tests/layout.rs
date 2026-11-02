//! The runtime layout, beyond what the golden file holds.

use nmux_wire::{Layout, segment};

#[test]
fn a_segment_is_a_letter_or_digit_then_up_to_63_safe_bytes() {
    assert_eq!(segment("session id", "abc-1.2_3"), Ok("abc-1.2_3"));
    assert!(segment("session id", &"a".repeat(64)).is_ok());
    assert!(segment("session id", &"a".repeat(65)).is_err());
    let err = segment("session id", "../x").unwrap_err();
    assert_eq!(err.to_string(), r#"invalid session id: "../x""#);
}

#[test]
fn paths_sit_under_the_runtime_directory() {
    let layout = Layout::new("/r");
    assert_eq!(layout.runtime_dir().to_str(), Some("/r"));
    assert_eq!(layout.ctl_sock("s1").unwrap().to_str(), Some("/r/s/s1/ctl.sock"));
    assert_eq!(layout.holder_spec("s1", 7).unwrap().to_str(), Some("/r/s/s1/holder-7.json"));
    assert_eq!(layout.log_file("s1", "holder").unwrap().to_str(), Some("/r/log/s1/holder.log"));
    assert_eq!(layout.holder_spec("s1", 1 << 53).unwrap_err().to_string(), "invalid holder gen: 9007199254740992");
}
