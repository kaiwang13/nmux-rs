//! `test/unit/linux-mounts.test.js`

use nmux_platform::hidepid_enabled;

#[test]
fn hidepid_detection_from_proc_mounts() {
    assert!(!hidepid_enabled("proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0\n"));
    assert!(hidepid_enabled("proc /proc proc rw,nosuid,hidepid=2 0 0\n"));
    assert!(hidepid_enabled("proc /proc proc rw,hidepid=invisible,gid=5 0 0\n"));
    assert!(!hidepid_enabled("proc /proc proc rw,hidepid=0 0 0\n"));
    assert!(!hidepid_enabled("proc /proc proc rw,hidepid=off 0 0\n"));
    assert!(!hidepid_enabled("proc /other proc rw,hidepid=2 0 0\n"));
}

#[test]
fn when_proc_is_mounted_more_than_once_the_last_entry_wins_not_the_first_hidepid_one() {
    assert!(!hidepid_enabled("proc /proc proc rw,hidepid=2 0 0\nproc /proc proc rw,relatime 0 0\n"));
    assert!(hidepid_enabled("proc /proc proc rw,relatime 0 0\nproc /proc proc rw,hidepid=2 0 0\n"));
    assert!(!hidepid_enabled("proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0\n"));
    assert!(hidepid_enabled("proc /proc proc rw,hidepid=2 0 0\n"));
}

#[test]
fn an_empty_hidepid_is_passed_over_as_the_node_pattern_passes_it() {
    assert!(hidepid_enabled("proc /proc proc rw,hidepid=,hidepid=2 0 0\n"));
}
