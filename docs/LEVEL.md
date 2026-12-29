# Where nmux-rs stands beside the Node nmux

nmux is made here from 0.5.0 on. The Node implementation in `../nmux` stopped at 0.5.0, level with this one but for what is
listed below, and stays as the SDK that programs written in Node reach sessions with, and as a host for one that cannot build
this binary. A change of behaviour is made here only; `tools/conformance.sh` still runs Node's suites against this binary, and
they must go on passing, or be changed where this binary is meant to differ.

Level with nmux 0.5.0 in what is not listed: nmux-vt, nmux-wire, the holder, the emulator, the kept history's writer, and the
server. All of them pass Node's conformance suite and its integration suites `cli`, `history`, `managed`, `flow` and
`plain-session`, with this binary as the command, the server and the holder. What the end of `plain-session.test.js` checks
inside Node's server is checked here in `crates/nmux-server/tests/core.rs` and `input.rs`; `drained.test.js` checks when Node's
sockets say they have drained, which the run loop here says itself.

Only here: `nmux __attach --json SPEC` (`crates/nmux-client/src/embed.rs`), the attach client in the words of a program that
embeds nmux and runs this binary. Node's client takes such words as functions, through its SDK.

Only here: the terminal's colour scheme and colours. A program that sets mode 2031 hears a terminal's reports of a new scheme
(`CSI ? 997 ; n n`), and one that asks with `CSI ? 996 n` is answered by a terminal (`Scheme` in
`crates/nmux-server/src/output/tracker.rs`); a terminal that attaches is asked for its scheme when the program wants it. The
holder answers OSC 10 and 11 with the colours of the terminal that attached last, and a terminal whose scheme changes is asked
its colours again. The server tells a holder that says `colors` among its caps with `COLORS` on pty.sock, and the attach client
passes on the colours its terminal says once it is attached. Node's server drops every report, and its holder answers with the
colours the session started with.

Only here: the kitty keyboard protocol (`crates/nmux-vt/src/kitty.rs`). The holder answers `CSI ? u` with the flags the
program has set on the screen it is on, which Node's holder leaves unanswered, so a program that asks for the protocol gets
it. The program's pushes, pops and sets never reach a terminal: each terminal is told the flags in force as one entry of
nmux's own, taken off before the screen changes, before RIS and when a new program starts. A join says them; a join in place
first takes off what the terminal held, and an attach client coming back says in its HELLO (`keyboard`) what it still holds.
The attach client asks its terminal `CSI ? u` along with its colours, and puts the keys of one that does not answer in the
form the flags ask for. Node's server passes a program's pushes and pops on as they are.

Only here: what a program set that a terminal attaching later should still show. The colours a program sets (OSC 4, 10, 11
and 12, and their resets) and a task's progress (OSC 9;4) are kept with its other settings and said in a join; a terminal
that leaves, or a new program, takes the progress off, and the colours stay, as they would after the program had run there
(`crates/nmux-vt/src/osc.rs`). A cell keeps the hyperlink it is in (OSC 8) and the prompt marks printed just before it
(OSC 133), through the history, a reflow and a compaction (`crates/nmux-term/src/attr.rs`): a join writes both, and the kept
history the links, which `plain` takes out again. Node's emulator keeps neither, and its join and history show a link as
underlined text.

Only here: a program's clipboard writes (OSC 52). An attach client says in its HELLO (`clipboard`) which of them its
terminal takes, from `clients.osc52`: `last-typist`, those written while it is the terminal that typed last, or `all`. The
default, `none`, takes none, where Node's default says `last-typist` and its server passes on none at all. A write goes to a
terminal as the program makes it, never in a join or in output sent again; a read is a query nobody answers; and a write
the pipeline cannot hold whole, longer than the lexer holds or stalled half way, reaches no terminal.

Only here: commands a key runs with the terminal lent to them. The configuration's `actions` names each (`{ "notes": ["vim",
"notes.md"] }`), a key is bound to that name as to `history`, and the command runs on the cooked terminal, on the alternate
screen, told `NMUX_SESSION` and `NMUX_SOCK`; the terminal joins the session again when it ends
(`crates/nmux-client/src/command.rs`). `nmux __attach` takes them in its spec's `config`, so a program that embeds nmux can
show a screen of its own over a session. Such a command can have the terminal go on to another session's client: it writes how
that one attaches, `{ "bin": …, "spec": { … } }`, to the file `NMUX_NEXT` names, and ends with 0. This client then leaves as
on detaching, with the line `switched`, and becomes that one, in the same process. Node's client runs actions only as
functions its SDK is given.

Only here: a session goes on under another server with its whole screen, however much it has printed. The next server reads
back what the holder's ring has; once that has wrapped, it begins in the middle of the output, and what was drawn and set
before is not in it, which a program that only draws what changes never draws again. So a server that leaves for the next
one writes its screen and the modes set, as of one place in the output, to the session's record (`left`), and the next one
puts them in place there (`crates/nmux-server/src/core/handover.rs`). After a crash there are the modes alone, and the
spec's `recover` says what is known of the program: `modes`, those it sets as it starts, and `nudge`, that it draws all of
its screen when its size changes, for which it is given another width for a moment. Node's has the ring and no more.

Only here: what a control request types (SEND, INPUT, RUN) is whole, so an ESC it ends with is a key, typed at once. Node's
holds it 40 ms for more, as a terminal's, and drops it with the client if that leaves first, as `nmux send NAME $'\x1b'`
does as soon as it is answered (`Router::flush`).

Only here: a key held with Alt is named `M-g` (`C-M-g` with Ctrl too), so `direct` and `bindings` can take it; Node names it
`g`, as though Alt were not held. The bar shows such a key as `Alt+G`.

Only here: `keys.macOption` (on unless false): what a Mac's Option key types with a letter, when the terminal is not set to
send Option as Alt, is also Alt and that letter, where that is bound: `©` is `M-g`. Option and E, I, N or U begins an accent
and sends nothing; with a space after it, its accent alone (`´`) is the key. Node has no such names.

Only here: `keys.tips`, the actions the bar names and the word for each (`{ "detach": "detach", "help": "help" }`, as Node has
them fixed), in order; those after how to leave go first, from the last, when the terminal is too narrow for them.

Only here: `kick-others`, an action a key can be bound to (`Ctrl+\ k`), sends every terminal away but the one it is pressed on,
as `nmux kick --others` does from inside the session. The client asks with a KICK on a control connection of its own, so a
session whose server is older does it too. A key for it is a tip of the bar only while another terminal is attached.

Only here: with `overlay.buttons` the bar has, after the name and the time, a button for each of `keys.tips` there is a key
for, with the character `keys.icons` has for its action, and before them the key bound to `buttons`, an action of the
client's that has the buttons take the mouse. While they have it a button that gives it back is in that key's place, and the
one the mouse is over says at the left what it does, as `keys.notes` has it, where there is room to say it of every one, and
else its key alone. On a terminal with a Nerd Font (HELLO's flag `nerdFont`), their ends are round and their icons those of
`keys.nerdIcons`; on any other nothing is drawn that the colour behind it can do, as VS Code's terminal leaves gaps beside
block characters. When they get the mouse a light goes over them, five pictures 35 ms apart, and a button's colour comes and
goes in two, unless the terminal has 256 colours or is behind. A terminal that has had the others sent away says for three
seconds how many there were (`sentAwayOne`, `sentAwayMany`). A terminal that reports the mouse no longer selects or scrolls
by itself, so the client asks for it (`?1003`, `?1006`) only from that key to a click, Escape or the key again. The server
draws the bar, so it is told which button the mouse is over (`BUTTONS`) and says where they are (`BUTTONS_AT`); WELCOME has
`buttons` where the bar has some, and with an older server the key rings. What is clicked is done as by its key. Meanwhile
typing goes to the program, its output is shown, and a bar over the session's last row stays there whatever the row has on
it. Afterwards the mouse is as the program had it: reports made before the terminal heard of that are dropped, unless the
program asks for such reports, and before detaching or lending the terminal, whose next reader would take them for typing,
the client waits until the terminal has answered a status query (a second at most). The client's own are joined into one
control, and those of each of an embedding program's parts (`notes.read`) into another.

Only here: `overlay.nerdFont` is whether a client's terminal shows a Nerd Font's icons, which no terminal can be asked.
`true` and `false` say so for any; `auto`, the default, is yes for one that has them built in, by the name it gives
(XTVERSION: Ghostty, WezTerm, kitty from 0.36), and for one that looks like one of `overlay.nerdFontIn`: its name and the
shape of its cells (XTWINOPS 14 over its columns and rows), which is its font's, so that the same terminal without the font
is another. `nmux __terminal` says what the one it runs in looks like. Any other has the plain bar. A client says in HELLO
that it knows of `buttons`; one that does not is not told of the key that has them take the mouse, and its bar says instead
that it is to attach again (`attachAgain`, `attachAgainShort`).

Only here: a client gives way to another release's when its session goes on under that one. The program that embeds nmux
says which release it is (`release` in the spec `nmux __attach` takes) and, in what its controller adds to WELCOME, which
one the server is of and what to run to be told how that one attaches (`client`: `release` and `argv`; it prints `bin` and
`spec`). A client that comes back to a server of another release than the one before it, and than its own, asks, tries that
client with `--check`, and once nothing is going on leaves as it does to lend the terminal and runs it in its place, in the
same process: `again` in the spec has the terminal's modes from before the first of them. What is typed meanwhile waits in
the terminal. One that does not start is not tried again. `clients` in STATUS has each one's `release`.

Only here: STATUS and the record have `lastDetachedAt`, when a terminal last left, however it did, or the session ended
under one. A server that takes a session over from another keeps that and `lifecycleSince`.

Only here: `overlay.barRow: "last"` puts the bar over the session's own last row while the session leaves it empty, as an
agent does with its cursor parked below its prompt, instead of on a row of the terminal below the session. The session then
has every row; the bar is taken off before output and drawn again after it, so what the output scrolls or writes there it
does to the terminal as to the session, and none of the bar goes into the scrollback. While the row has something on it the
bar steps aside. A HELLO or RESIZE says it with `over`. Only an emulator that follows the pty's size can say which row is
the terminal's last, so with `stream.repaint` the bar is never drawn over a row.

Only here: a terminal with a bar is made to show the session where the emulator has it before the bar is drawn or taken off
after a change of size, the pty's or its own, since either puts the cursor where the emulator has it. Its screen is written over
once the sizes agree, or before the next output if that is sooner, also on a terminal bigger than the session, on the last of
its rows. Node writes over only a terminal of exactly the pty's size, and this one, before, left out those with the bar over the
session's last row: a prompt drawn by relative moves then went above the last one, which stayed. One with the bar below the
session that gets shorter also has its cursor taken off the bar's row, where output wrote lines over. The bar is taken off
before output is parsed, not after, so that what is put back is the pen of before it.

Only here: with `stream.repaint` (an emulator of a fixed size), the bar is drawn between DECSC and DECRC, so the terminal
keeps the cursor, pen, character set and origin mode itself. Node's, and this one before, put back where its emulator had
the cursor, which output that moved it relatively before the pty changed size had put on another row than the terminal's,
and the program's next relative move went from there.

## For the server

- Output is lexed twice: once by the pipeline, and again by the emulator from the chunk's bytes. One parse, as `docs/DESIGN.md`
  has it, needs the chunk to carry its tokens, through the edits the emulator makes to them and the places it divides them.
  The second lex is about a tenth of the emulator's time on plain lines and a quarter on coloured ones (0.3 and 1.4 ms of
  CPU a MB, of 2.8 and 5.5).

## For the client and the command

The client and every subcommand are ported, and pass Node's conformance suite and `test/integration/cli.test.js` and
`history.test.js`, with this binary's server and with Node's (`NMUX_SERVER_BIN`). What still differs, and where it is in Node:

- `nmux doctor` (`src/cli/doctor.js`) has no `node` and `node-pty` lines: it says `nmux`, `native addon: built in` and
  `pty: built in`.
- A pattern for `search` or `wait --text` (`new RegExp` in `src/cli/main.js`) is read as V8 reads it, refused in V8's words,
  and matches what V8 matches, over 2,000 patterns V8 was asked about and 30,000 more at random. Three rare forms still
  differ, which `crates/nmux-history/src/read/pattern.rs` names.
- The shell start-up files are built into the binary and written to `run/shell` in the runtime directory, where Node uses its
  own `shell/` (`src/cli/shells.js`).
