# What nmux has that nmux-rs does not yet

The two move together. A change to `../nmux` that this repository has not caught up with is listed here, with where it lives
there, and taken off when it is ported and the conformance suite passes against this binary. Level with nmux 0.4.2 in what is
not listed: nmux-vt, nmux-wire, the holder, the emulator, the kept history's writer, and the server, which Node's command runs
with `NMUX_SERVER_BIN` and passes all of `test/conformance`, `test/integration/cli.test.js` and
`test/integration/history.test.js` with.

## For the server

- `test/integration/{plain-session,managed,flow,drained}.test.js` drive Node's `startSession` in the test's own process, which the
  Rust server is not.
- Output is lexed twice: once by the pipeline, and again by the emulator from the chunk's bytes. One parse, as `docs/DESIGN.md`
  has it, needs the chunk to carry its tokens, through the edits the emulator makes to them and the places it divides them.
  The second lex is about a tenth of the emulator's time on plain lines and a quarter on coloured ones (0.3 and 1.4 ms of
  CPU a MB, of 2.8 and 5.5).

## For the client and the command

The client and every subcommand are ported, and pass Node's conformance suite and `test/integration/cli.test.js` and
`history.test.js`, with this binary's server and with Node's (`NMUX_SERVER_BIN`). What still differs, and where it is in Node:

- `nmux doctor` (`src/cli/doctor.js`) has no `node` and `node-pty` lines: it says `nmux`, `native addon: built in` and
  `pty: built in`.
- A pattern that JavaScript takes and `fancy-regex` does not is refused, and a bad one is said in `fancy-regex`'s words after
  `bad pattern: Invalid regular expression: /…/: ` (`new RegExp` in `search` and `wait` of `src/cli/main.js`). `\d`, `\w`,
  `\s`, `\b`, `.`, lookaround, backreferences and a stray `{` mean what they mean to JavaScript.
- The picker reads its answer with the terminal's own line editing, where Node's `readline` edits it itself (`pick` in
  `src/cli/main.js`).
- The shell start-up files are built into the binary and written to `run/shell` in the runtime directory, where Node uses its
  own `shell/` (`src/cli/shells.js`).
