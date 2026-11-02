# What nmux has that nmux-rs does not yet

The two move together. A change to `../nmux` that this repository has not caught up with is listed here, with where it lives
there, and taken off when it is ported and the conformance suite passes against this binary. Level with nmux 0.4.1 in what is
not listed: nmux-vt, nmux-wire, the holder, and the emulator.

## For the server

- `UNWRITTEN` takes `{ansi}`, answers `{first, count, bytes}` with one `rows\tat\ttext` line per line in its OUTPUT, and answers once the
  spool's queue is on disk (`Session.unwritten`). A `DETACH` with `drain` is remembered as having everything sent (`_remember` in
  `src/server/clients/hub.js`), and a HELLO with `flags.sameScreen` is joined over the screen it left (`overScreen` in `snapshot.js`,
  `runJoin` in `join.js`).

- **Kept history**, byte-identical to Node's files. `src/wire/history.js` is the format; `src/server/output/spool.js` writes it:
  - queued writes that never make the session wait; rows counted and dropped past `QUEUE_BYTES`, and the queue let go once a
    write fails;
  - chunks become lines in the write loop, so every file starts with a time line, and a time line whenever a row's time is a
    second or more from the last one written; a file that starts with lost rows is named after the first of them;
  - 64 MiB files that are never removed when `keep`, and `meta.json`;
  - on open, the file is cut back to just after its last whole mark, however far back that is, and an empty last file is removed;
  - closing waits for a write under way and opens nothing after.
- **Times per row** (`emulator.js`): each row keeps the arrival time of the last batch whose cursor went from, to or past it,
  moved with xterm's lines on a reflow; a line goes to the spool at its latest time.
- **Rows nothing printed on** at the top of a fixed emulator are not history, and `unwritten` numbers lines as the spool will
  (nmux 5780bea).
- **Shutdown** finishes the history before it lets go of `sessiond.lock`, and a recovering server waits up to 15 s for that lock
  (`src/server/main.js`). `finishWriting` waits for the emulator and `spoolRest` before the disk's deadline.
- **The picture behind a quiet session and the day line**: `src/server/clients/ambient.js`, `src/server/output/watermark.js`,
  `buildRedraw` and `putBack` in `snapshot.js`, `underneath` in `adapter.js`, and the `overlay` section of the configuration.
  It is laid out on the pty, not a fixed emulator; it keeps a cell from any text; a resize only marks the screen to draw again.
- **Joins state the modes with what is off first** (`modeBytes` in `snapshot.js`): xterm reports the mouse one way at a time.
- `NMUX_HOLDER_BIN` in `src/server/main.js`: how a holder is started.

## For the client and the command

The client and every subcommand are ported, and pass Node's conformance suite and `test/integration/cli.test.js` and
`history.test.js` with Node's server (`NMUX_SERVER_BIN`). What still differs, and where it is in Node:

- `nmux __server` is not built: until it is, a session's server is the one `NMUX_SERVER_BIN` names (`src/server/run.js`).
- `nmux doctor` (`src/cli/doctor.js`) has no `node` and `node-pty` lines: it says `nmux`, `native addon: built in` and
  `pty: built in`.
- A pattern that JavaScript takes and `fancy-regex` does not is refused, and a bad one is said in `fancy-regex`'s words after
  `bad pattern: Invalid regular expression: /…/: ` (`new RegExp` in `search` and `wait` of `src/cli/main.js`). `\d`, `\w`,
  `\s`, `\b`, `.`, lookaround, backreferences and a stray `{` mean what they mean to JavaScript.
- The picker reads its answer with the terminal's own line editing, where Node's `readline` edits it itself (`pick` in
  `src/cli/main.js`).
- `stop --all` and `ls` ask one session after another, where Node asks them all at once.
- The shell start-up files are built into the binary and written to `run/shell` in the runtime directory, where Node uses its
  own `shell/` (`src/cli/shells.js`).
