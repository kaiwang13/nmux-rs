# What nmux has that nmux-rs does not yet

The two move together. A change to `../nmux` that this repository has not caught up with is listed here, with where it lives
there, and taken off when it is ported and the conformance suite passes against this binary. Level with nmux 0.4.1 and 28bf519
in what is not listed: nmux-vt, nmux-wire, the holder, the emulator, the kept history's writer, and the server, which Node's
command runs with `NMUX_SERVER_BIN` and passes all of `test/conformance`, `test/integration/cli.test.js` and
`test/integration/history.test.js` with.

## For the server

- Unit tests not translated yet: `test/unit/shell-tracker.test.js`, `ambient.test.js` and `agent.test.js` test parts with a fake
  emulator or session that the Rust types do not take; what they check runs in the conformance suite (`shell.test.js`,
  `overlay.test.js`) and in `crates/nmux-server/tests/core.rs`.
- `test/integration/{plain-session,managed,flow,drained}.test.js` drive Node's `startSession` in the test's own process, which the
  Rust server is not.
- Output is lexed twice: once by the pipeline, and again by the emulator from the chunk's bytes. One parse, as `docs/DESIGN.md`
  has it, needs the chunk to carry its tokens.

## For the client and the command

- `src/client/history.js`: reading, searching, and a pager on a history (`nmux search`, `nmux view`, `nmux new --keep`), gaps
  as spaces, lost rows as a line, the pager waited for whatever happens and given ^C.
- The attach client draws a `PAINT` only at the size it was made for, takes it back before any output, an overlay or detaching,
  forgets it on a resize, and says `flags.paint` and its `colors` in HELLO. Keys typed while it asks the terminal its colours
  are the session's.
- `Ctrl+\ h`: the terminal detaches with `drain`, a pager has it on the alternate screen, and it joins again with `sameScreen`
  (`lend`/`lent` in `attach.js`, `lend`/`takeBack` in `terminal.js`).
