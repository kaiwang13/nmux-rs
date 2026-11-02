//! The `nmux` command. So far it is `nmux __server` and `nmux __holder`, which are how a session's server and holder run.

use std::ffi::OsString;

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    match args.get(1).and_then(|a| a.to_str()) {
        Some("__holder") => std::process::exit(nmux_holder::main(&args[2..])),
        Some("__server") => std::process::exit(nmux_server::run::main(&args[2..])),
        _ => {
            eprintln!("nmux: only `nmux __server` and `nmux __holder` are built so far");
            std::process::exit(2);
        }
    }
}
