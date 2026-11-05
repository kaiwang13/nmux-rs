//! Commands a key runs with the terminal lent to them: how the configuration names them, and what they are told.

use std::fs;
use std::path::Path;

use nmux_client::command::run_lent;
use nmux_client::config::Config;
use serde_json::json;

#[test]
fn actions_are_commands_by_name_and_what_is_not_a_command_is_left_out() {
    let config = Config::from_value(&json!({ "actions": {
        "notes": ["vim", "notes.md"], "empty": [], "number": ["a", 1], "text": "vim",
    } }));
    assert_eq!(config.commands(), [("notes".to_owned(), vec!["vim".to_owned(), "notes.md".to_owned()])]);
    assert_eq!(Config::default().commands(), []);
}

#[test]
fn a_command_runs_once_the_terminal_is_lent_and_is_told_the_session() {
    let dir = std::env::temp_dir().join(format!("nmuxc-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let out = dir.join("told");
    let argv = ["sh".to_owned(), "-c".to_owned(), r#"printf '%s %s' "$NMUX_SESSION" "$NMUX_SOCK" > "$0""#.to_owned()];
    let argv = [&argv[..], &[out.display().to_string()]].concat();
    run_lent(&argv, "api", Path::new("/run/s/ctl.sock"), &mut || false);
    assert!(!out.exists(), "not run when the terminal is not this client's to lend");
    let mut asked = 0;
    run_lent(&argv, "api", Path::new("/run/s/ctl.sock"), &mut || {
        asked += 1;
        true
    });
    assert_eq!(asked, 1);
    assert_eq!(fs::read_to_string(&out).unwrap(), "api /run/s/ctl.sock");
    let _ = fs::remove_dir_all(&dir);
}
