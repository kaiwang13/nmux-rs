//! The `nmux` command. As `nmux __holder …` and `nmux __server …` it is instead a session's holder or server, which is how one
//! binary is all of nmux, and either implementation can run the other's.

use std::ffi::OsString;

mod cli;

/// `nmux __server`, until it is built: a session's server, as `src/server/run.js` is. Meanwhile `NMUX_SERVER_BIN` names a
/// server that is.
fn server(_args: &[OsString]) -> i32 {
    eprintln!("nmux: __server is not built yet: set NMUX_SERVER_BIN to a server that is");
    2
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    match args.get(1).and_then(|a| a.to_str()) {
        Some("__holder") => std::process::exit(nmux_holder::main(&args[2..])),
        Some("__server") => std::process::exit(server(&args[2..])),
        _ => {}
    }
    let words: Vec<String> = args.iter().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    std::process::exit(cli::main(&words));
}
