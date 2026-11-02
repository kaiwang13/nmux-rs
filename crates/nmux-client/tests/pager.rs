//! The pager half of `test/unit/history-read.test.js`: a pager is waited for whatever happens to the lines, and a terminal
//! that has gone gets none.

use std::io;
use std::path::PathBuf;

use nmux_client::pager::{Output, page};
use nmux_history::read::{Line, Paged};

fn paged(body: &str) -> Paged {
    Paged { head: String::new(), body: body.to_owned(), line: Line { row: 0, at: 0, text: String::new(), lost: None } }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nmux-pager-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_pager_is_waited_for_and_given_the_end_of_its_input_even_when_reading_the_history_fails_on_the_way() {
    let dir = scratch("fails");
    let out = dir.join("paged");
    let lines = vec![Ok(paged("one\n")), Err(io::Error::other("EIO"))];
    let pager = format!("cat > {}; echo done >> {}", out.display(), out.display());
    let result = page(lines.into_iter(), &[], &Output { tty: true, pager: Some(pager) }, None);
    assert_eq!(result.unwrap_err().to_string(), "EIO");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "one\ndone\n", "it ran to its end before the error came back");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_terminal_that_has_gone_by_the_time_the_pager_would_start_gets_none() {
    let mut started = false;
    let lines = std::iter::from_fn(|| {
        started = true;
        None::<io::Result<Paged>>
    });
    let mut take = || false;
    let code = page(lines, &[], &Output { tty: true, pager: Some("false".to_owned()) }, Some(&mut take)).unwrap();
    assert_eq!(code, 0);
    assert!(!started);
}

#[test]
fn the_pager_is_given_its_arguments_and_its_exit_code_is_the_commands() {
    let dir = scratch("args");
    let out = dir.join("args");
    let pager = format!("printf '%s|' > {}", out.display());
    let args = ["-p".to_owned(), "a b".to_owned()];
    let code = page(std::iter::once(Ok(paged("x\n"))), &args, &Output { tty: true, pager: Some(pager) }, None).unwrap();
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "-p|a b|");
    let code = page(std::iter::empty(), &[], &Output { tty: true, pager: Some("exit 3; :".to_owned()) }, None).unwrap();
    assert_eq!(code, 3);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_pager_that_quits_before_the_end_is_how_one_is_used() {
    let many = (0..100_000).map(|i| Ok(paged(&format!("line {i}\n"))));
    let code = page(many, &[], &Output { tty: true, pager: Some("head -n 1 >/dev/null".to_owned()) }, None).unwrap();
    assert_eq!(code, 0);
}
