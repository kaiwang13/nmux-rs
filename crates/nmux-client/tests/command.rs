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
    assert_eq!(run_lent(&argv, "api", Path::new("/run/s/ctl.sock"), &mut || false), None);
    assert!(!out.exists(), "not run when the terminal is not this client's to lend");
    let mut asked = 0;
    let next = run_lent(&argv, "api", Path::new("/run/s/ctl.sock"), &mut || {
        asked += 1;
        true
    });
    assert_eq!(next, None, "it named none");
    assert_eq!(asked, 1);
    assert_eq!(fs::read_to_string(&out).unwrap(), "api /run/s/ctl.sock");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_command_can_name_the_client_that_has_the_terminal_after_it() {
    let dir = std::env::temp_dir().join(format!("nmuxc-next-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("ctl.sock");
    let run = |script: &str| run_lent(&["sh", "-c", script].map(str::to_owned), "api", &sock, &mut || true);
    let next = run(r#"echo '{"bin":"true","spec":{"name":"web"}}' > "$NMUX_NEXT""#).unwrap();
    assert_eq!(next.name(), "web");
    assert_eq!(run(r#"echo '{"bin":"false","spec":{"name":"web"}}' > "$NMUX_NEXT""#), None, "it does not start");
    assert_eq!(run(r#"echo '{"bin":"true","spec":{"name":"web"}}' > "$NMUX_NEXT"; exit 1"#), None, "it failed");
    assert_eq!(run(r#"echo web > "$NMUX_NEXT""#), None);
    assert_eq!(run("true"), None, "nothing of an earlier one is left");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(&dir);
}
