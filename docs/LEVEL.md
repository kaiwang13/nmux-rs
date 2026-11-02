# What nmux has that nmux-rs does not yet

The two move together. A change to `../nmux` that this repository has not caught up with is listed here, with where it lives
there, and taken off when it is ported and the conformance suite passes against this binary. Level with nmux 0.4.1 in what is
not listed: nmux-vt, nmux-wire's frames, the holder, and the emulator.

## In crates that exist

- `nmux-wire` messages:
  - `DETACH` may say `drain: true`: the client reads on until its BYE, so it is remembered as having everything sent (`_remember`
    in `src/server/clients/hub.js`).
  - HELLO's `flags.sameScreen` says the terminal still shows the screen it left, which a returning join then writes over
    (`overScreen` in `snapshot.js`, `runJoin` in `join.js`).
  - `PAINT` carries `cols` and `rows`.
  - `UNWRITTEN` takes `{ansi}`, answers `{first, count, bytes}` with one `rows\tat\ttext` line per line in its OUTPUT, and answers
    once the spool's queue is on disk (`Session.unwritten`).

## For the server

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

- `src/client/history.js`: reading, searching, and a pager on a history (`nmux search`, `nmux view`, `nmux new --keep`), gaps
  as spaces, lost rows as a line, the pager waited for whatever happens and given ^C.
- `src/base/time.js`: times as a person writes them, in a time zone, with `TZ` as the C library writes it.
- The attach client draws a `PAINT` only at the size it was made for, takes it back before any output, an overlay or detaching,
  forgets it on a resize, and says `flags.paint` and its `colors` in HELLO. Keys typed while it asks the terminal its colours
  are the session's.
- `Ctrl+\ h`: the terminal detaches with `drain`, a pager has it on the alternate screen, and it joins again with `sameScreen`
  (`lend`/`lent` in `attach.js`, `lend`/`takeBack` in `terminal.js`).
