# What nmux has that nmux-rs does not yet

The two move together. A change to `../nmux` that this repository has not caught up with is listed here, with where it lives
there, and taken off when it is ported and the conformance suite passes against this binary.

## In crates that exist

- `nmux-vt`, `nmux-wire`: the lexer lets an overlong sequence go (`HOLD_BYTES`), `ModeState` remembers at most `RAW_MODES`
  raw modes, and `FrameDecoder` refuses a DATA or WRITE frame too short for its head. Being ported with the holder.
- `nmux-wire`: `DETACH` may say `drain: true`: the client reads on until its BYE, so it is remembered as having everything sent
  (`_remember` in `src/server/clients/hub.js`). HELLO's `flags.sameScreen` says the terminal still shows the screen it left, which
  a returning join then writes over (`overScreen` in `snapshot.js`, `runJoin` in `join.js`). `PAINT` carries `cols` and `rows`.
- `nmux-wire`: `UNWRITTEN` takes `{ansi}`, answers `{first, count}` with one `rows\tat\ttext` line per line in its OUTPUT, and
  answers once the spool's queue is on disk (`src/server/session/session.js`).

- `nmux-vt` already gives no empty tokens, as Node now does (nmux 6df2b06).
- Node's emulator is being made to stop where this one already does: ED1 at the bottom right, huge counts, the alternate screen
  read from its own `baseY`, trims counted after a reset, and characters cut at write slices. When it does, the generator's
  set-aside cases come back in.

## For the server

- **Kept history.** `src/wire/history.js` is the format; `src/server/output/spool.js` writes it: queued writes that never make
  the session wait, rows counted and dropped past `QUEUE_BYTES`, a time line at most once a second, 64 MiB files that are never
  removed when `keep`, and `meta.json`. The files must be byte-identical to Node's.
- **The picture behind a quiet session and the day line.** `src/server/clients/ambient.js`, `src/server/output/watermark.js`,
  `buildRedraw` and `putBack` in `snapshot.js`, `underneath` in `adapter.js`; the `overlay` section of the configuration.
- **Joins state the modes with what is off first** (`modeBytes` in `snapshot.js`): xterm reports the mouse one way at a time.
- `NMUX_HOLDER_BIN` in `src/server/main.js`: how a holder is started.

## For the client and the command

- `src/client/history.js`: reading, searching, and a pager on a history; `nmux search`, `nmux view`, `nmux new --keep`.
- `src/base/time.js`: times as a person writes them, in a time zone.
- The attach client answers `PAINT` and takes the picture back before any output, a resize, an overlay or detaching
  (`src/client/attach.js`), and says `flags.paint` and its `colors` in HELLO.
- `Ctrl+\ h`: the terminal lent to a pager (`lend` in `attach.js`, `lend`/`takeBack` in `terminal.js`).
