//! A command a key runs with the terminal lent to it, as the configuration's `actions` name them: an editor for notes, or a
//! program that embeds nmux and has a screen of its own to show. It is told which session it was run from, so that it can
//! reach it, and the terminal is this client's again when it ends.
//!
//! It can also have the terminal go on to another client, such as one of a session that was picked in it: it writes how that one
//! attaches to the file `NMUX_NEXT` names, as a release that takes over says it ([`crate::successor`]).

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use crate::successor::{self, Successor};

/// Runs `argv` once `take` says the terminal is this client's to lend, and waits for it to end. `NMUX_SESSION` is the
/// session's name and `NMUX_SOCK` its socket. A command that cannot be run says so, and the terminal goes back at a key. The
/// client that is to have the terminal then, if the command named one that starts.
pub fn run_lent(argv: &[String], session: &str, sock: &Path, take: &mut dyn FnMut() -> bool) -> Option<Successor> {
    let (program, rest) = argv.split_first()?;
    if !take() {
        return None;
    }
    // Beside the session's socket, where only this account can write.
    let next = sock.with_file_name(format!("next.{}", nmux_platform::pid()));
    let _ = fs::remove_file(&next);
    let ran = Command::new(program)
        .args(rest)
        .env("NMUX_SESSION", session)
        .env("NMUX_SOCK", sock)
        .env("NMUX_NEXT", &next)
        .status();
    let named = fs::read(&next).ok();
    let _ = fs::remove_file(&next);
    match ran {
        Ok(status) => named.filter(|_| status.success()).and_then(|said| successor::read(&said)),
        Err(e) => {
            eprint!("nmux: {program}: {e}\r\n(a key goes back)");
            let _ = std::io::stdin().read(&mut [0u8; 1]);
            None
        }
    }
}
