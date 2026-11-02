# nmux-rs

`nmux` in Rust: the same tool, with the same commands, wire protocol and files, at a fraction of the cost. See `../nmux` for what it does, and `docs/ROUTE.md` for why this exists.

## Status

Everything is ported: the holder, the server, the emulator, the kept history, the attach client and every subcommand. It is level with nmux 0.4.2 except
for what `docs/LEVEL.md` lists, and the version numbers move together.

One session costs about 4.5 MB in its server and 3.7 MB in its holder, where Node's costs about 115 MB. The emulator parses output 6 to 30 times faster than
`@xterm/headless` (numbers in `docs/ROUTE.md` and the commit that measured them).

The two implementations run each other's parts. `NMUX_SERVER_BIN` and `NMUX_HOLDER_BIN` name the binary that serves or holds a session, run as `BIN __server`
or `BIN __holder`, and Node's `bin/nmux.js` answers both too. A session started by one can be taken over by the other.

## Building and checking

```sh
cargo build --release -p nmux          # target/release/nmux
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
TMPDIR=/tmp cargo test --workspace     # tests make unix sockets, whose paths must stay short
sh tools/conformance.sh                # Node's conformance suite in ../nmux, against this binary
```

`tools/conformance.sh` passes its arguments on to `node --test`, so more of Node's suites can be run the same way, for example
`../nmux/test/integration/cli.test.js`.
