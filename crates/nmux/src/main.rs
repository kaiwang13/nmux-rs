//! The `nmux` command. So far it is only `nmux __holder --spec FILE`, which is how a server starts a holder.

use std::ffi::OsString;

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.get(1).is_some_and(|a| a == "__holder") {
        std::process::exit(nmux_holder::main(&args[2..]));
    }
    eprintln!("nmux: only `nmux __holder --spec FILE` is built so far");
    std::process::exit(2);
}
