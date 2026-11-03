'use strict';
// Writes frames.golden and layout.golden by running the Node code, which is the reference: `node tests/data/generate.js` from
// crates/nmux-wire, with ../nmux beside this repository. golden.rs replays it in both directions.
//
// Each line is one frame as Node encodes it, with what Node's decoder makes of it. Control messages are built the way the
// Node code builds them, field for field and in the same order, through holder-wire.js where it is involved.
const fs = require('node:fs');
const path = require('node:path');

const NMUX = path.resolve(__dirname, '../../../../../nmux/src');
const { encodeFrame, FrameDecoder } = require(`${NMUX}/wire/framing.js`);
const { T, encodeData, decodeData, encodeWrite, decodeWrite } = require(`${NMUX}/wire/proto.js`);
const { helloToWire, lflagToWire } = require(`${NMUX}/wire/holder-wire.js`);
const { sessionLayout } = require(`${NMUX}/wire/layout.js`);

const lines = [];
const hex = (b) => Buffer.from(b).toString('hex');

/**
 * A frame and what Node decodes from it. `typed`: the Rust side reads it as one of its message types, which it does not for
 * a type nobody knows, or a field of a type the Node code never sends there. `exact`: decoding and encoding again gives
 * these bytes, which is so for everything the Node code sends. The JSON Node read is kept for those, as the other cannot
 * all be written down as JSON that Rust reads.
 */
function frame(name, bytes, { typed = true, exact = true } = {}) {
  const [f, ...rest] = new FrameDecoder().push(bytes);
  if (rest.length) throw new Error(`${name}: more than one frame`);
  const entry = { name, hex: hex(bytes), type: f.type, typed, exact };
  if (f.type === T.CONTROL && exact) entry.json = f.payload;
  if (f.type === T.DATA) { const d = decodeData(f.payload); entry.data = { offset: d.offset, bytes: hex(d.bytes) }; }
  if (f.type === T.WRITE) { const w = decodeWrite(f.payload); entry.write = { watchId: w.watchId, loneEsc: w.loneEsc, bytes: hex(w.bytes) }; }
  lines.push(JSON.stringify(entry));
}
const control = (name, obj, opts) => frame(name, encodeFrame(T.CONTROL, obj), opts);

/** Bytes Node's decoder refuses, with its code and message. */
function refused(name, bytes) {
  try { new FrameDecoder().push(bytes); } catch (e) { lines.push(JSON.stringify({ name, hex: hex(bytes), error: { code: e.code, message: e.message } })); return; }
  throw new Error(`${name}: accepted`);
}

/** A DATA or WRITE payload Node's codec refuses. */
function badPayload(name, kind, payload) {
  try { (kind === 'data' ? decodeData : decodeWrite)(payload); } catch (e) { lines.push(JSON.stringify({ name, payload: kind, hex: hex(payload), error: { code: 'RangeError', message: e.message } })); return; }
  throw new Error(`${name}: accepted`);
}

const raw = (type, body) => { const b = Buffer.from(body); const h = Buffer.alloc(5); h.writeUInt32BE(b.length + 1, 0); h[4] = type; return Buffer.concat([h, b]); };

// ---- ctl.sock, from a client: ctlclient.js, sdk/client.js, client/link.js and client/attach.js ----
control('HELLO control (ctlclient.js)', { t: 'HELLO', proto: 1, role: 'control', cols: 0, rows: 0, cursorRow: 0, focus: false, tty: null, pid: 4242, label: 'cli', termProgram: null, flags: { shrink: false, allowSetup: false } });
control('HELLO control (sdk)', { t: 'HELLO', proto: 1, role: 'control', cols: 0, rows: 0, cursorRow: 0, focus: false, tty: null, pid: 4242, label: 'ccs', termProgram: null, flags: {} });
control('HELLO attach', { t: 'HELLO', proto: 1, role: 'attach', cols: 120, rows: 40, cursorRow: 12, focus: true, tty: '/dev/pts/3', pid: 4243, label: 'vscode ✓', termProgram: 'vscode', terminal: 'vscode:/dev/pts/3', agent: '/tmp/ssh-x/agent.1', resume: { gen: 2, offset: 12345, cols: 120, rows: 40 }, flags: { shrink: false, allowGated: true, allowSetup: true, view: false } });
control('HELLO attach with nothing to resume', { t: 'HELLO', proto: 1, role: 'attach', cols: 80, rows: 24, cursorRow: 24, focus: true, tty: null, pid: 4244, label: 'tmux', termProgram: null, terminal: null, agent: null, resume: null, flags: { shrink: true, allowGated: false, allowSetup: false, view: true } });
control('HELLO attach with colours, after a pager (0.4)', { t: 'HELLO', proto: 1, role: 'attach', cols: 120, rows: 40, cursorRow: 40, focus: true, tty: null, pid: 4245, label: 'xterm', termProgram: null, terminal: 'xterm:-', agent: null, resume: null, colors: { fg: 'rgb:c5c5/c8c8/c6c6', bg: null }, flags: { shrink: false, allowGated: false, allowSetup: false, view: false, bar: true, truecolor: true, sameScreen: true } });
control('HELLO from a newer client', { t: 'HELLO', proto: 2, role: 'attach', cols: 80, rows: 24, cursorRow: 1, focus: false, tty: null, pid: 1, label: 'x', termProgram: null, flags: { shrink: false }, future: { a: [1, 2] } });
control('REQ', { t: 'REQ', id: 1, op: 'STATUS', args: {} });
control('REQ with arguments', { t: 'REQ', id: 17, op: 'RUN', args: { text: 'ls -l', queue: true } });
control('DETACH', { t: 'DETACH', received: 1234567 });
control('DETACH reading on until its BYE', { t: 'DETACH', received: 77, drain: true });
control('REDRAW', { t: 'REDRAW' });
control('RESYNC', { t: 'RESYNC', alt: false, skipped: 4096 });
control('RESYNC with skipped undefined', { t: 'RESYNC', alt: false, skipped: undefined });
control('RESIZE', { t: 'RESIZE', cols: 100, rows: 30 });
control('RESIZE from a terminal with nmux\'s bar (0.5)', { t: 'RESIZE', cols: 100, rows: 29, bar: true });
control('PING', { t: 'PING', seq: 1 });
control('PONG', { t: 'PONG', seq: 99 });
// ---- ctl.sock, from the server: control.js, hub.js, adapter.js, join.js, snapshot.js ----
control('WELCOME', { t: 'WELCOME', proto: 1, id: 'abc123', name: 'work', clientId: 'c1', pty: { cols: 120, rows: 40 }, lifecycle: 'RUNNING', policy: { floorCols: 80, floorRows: 24, hardMinCols: 40 }, ping: { intervalMs: 5000, timeoutMs: 15000 } });
control('WELCOME to a terminal whose bar is drawn', { t: 'WELCOME', proto: 1, id: 'abc123', name: 'work', clientId: 'c2', pty: { cols: 120, rows: 39 }, lifecycle: 'RUNNING', policy: { floorCols: 80, floorRows: 24, hardMinCols: 40 }, ping: { intervalMs: 5000, timeoutMs: 15000 }, bar: true });
control('WELCOME with controller fields', { t: 'WELCOME', proto: 1, id: 'abc123', phase: 'ready', zeta: { b: 1, a: 2 }, name: 'work', clientId: 'k2', pty: { cols: 120, rows: 40 }, lifecycle: 'RUNNING', policy: { floorCols: 80, floorRows: 24, hardMinCols: 40 }, ping: { intervalMs: 5000, timeoutMs: 15000 } });
control('STATE', { t: 'STATE', lifecycle: 'RUNNING', name: 'work', pty: { cols: 120, rows: 40 }, alt: false, clients: [
  { id: 'c1', label: 'vscode', view: false, cols: 120, rows: 40, phase: 'LIVE', stalled: false, unresponsive: false, lastInputAt: 1234.567891 },
  { id: 'c2', label: 'tmux', view: true, cols: 80, rows: 24, phase: 'JOINING', stalled: true, unresponsive: false, lastInputAt: 0 }] });
control('STATE with controller fields', { t: 'STATE', lifecycle: 'BLOCKED', name: 'work', zeta: 1, attention: true, alpha: { y: [1, 'x', null], b: false }, pty: { cols: 120, rows: 40 }, alt: true, clients: [] });
control('STATE from a server before name', { t: 'STATE', lifecycle: 'RUNNING', claude: { name: 'old', phase: 'x' }, pty: { cols: 80, rows: 24 }, alt: false, clients: [] });
control('RES', { t: 'RES', id: 1, ok: true, data: { id: 'abc', lifecycle: 'RUNNING', pty: { cols: 1, rows: 2 }, z: 1, a: 2 } });
control('RES refused', { t: 'RES', id: 3, ok: false, error: 'UNSUPPORTED' });
control('RES with null data', { t: 'RES', id: 4, ok: true, data: null });
control('EVENT', { t: 'EVENT', event: 'command', phase: 'refused', run: 3, error: 'BUSY' });
control('EVENT lifecycle', { t: 'EVENT', event: 'lifecycle', to: 'RUNNING', from: 'STARTING', at: 12.5 });
control('REFUSE below the floor', { t: 'REFUSE', code: 'BELOW_FLOOR', need: { cols: 80, rows: 24 }, text: 'this terminal is 70x24' });
control('REFUSE', { t: 'REFUSE', code: 'PROTO', need: null, text: 'expected HELLO' });
control('BYE', { t: 'BYE', reason: 'USER', autoRejoin: false, text: '' });
control('BYE kicked', { t: 'BYE', reason: 'KICKED', autoRejoin: false, text: 'detached by alice', by: 'alice' });
control('BYE to come back', { t: 'BYE', reason: 'SESSION_ENDING', autoRejoin: true, text: 'restarting', resume: { gen: 4, offset: 777, cols: 120, rows: 40 } });
control('BYE ended with a code', { t: 'BYE', reason: 'SESSION_ENDING', autoRejoin: false, text: '', ended: 0 });
control('BYE ended by a signal', { t: 'BYE', reason: 'SESSION_ENDING', autoRejoin: false, text: '', ended: 'SIGTERM' });
control('BYE ended, how not known', { t: 'BYE', reason: 'SESSION_ENDING', autoRejoin: false, text: '', ended: null });
control('NOTICE', { t: 'NOTICE', level: 'warn', code: 'PAUSED', text: 'paused below the 80x24 floor' });
control('SNAPSHOT_BEGIN', { t: 'SNAPSHOT_BEGIN', lines: 0, truncatedBefore: null });
control('SNAPSHOT_BEGIN truncated', { t: 'SNAPSHOT_BEGIN', lines: 9000, truncatedBefore: 123456 });
control('SNAPSHOT_END', { t: 'SNAPSHOT_END' });
control('RESYNC_BEGIN', { t: 'RESYNC_BEGIN' });
// ---- pty.sock, from the holder: holder/server.js, holder/child.js, holder/main.js ----
const exit = { t: 'EXIT', code: 0, signal: null, at: '2026-11-01T22:00:00.000Z', shuttingDown: false, detectedBy: 'pty' };
const hello = { t: 'H_HELLO', proto: 1, holderVersion: '0.2.0', gen: 3, pid: 100, procStart: '12345', child: { pid: 101, procStart: '12346' }, pty: { cols: 120, rows: 40 },
  ring: { start: 0, end: 5000 }, resizeLog: [{ offset: 0, cols: 120, rows: 40 }, { offset: 4000, cols: 100, rows: 30 }], exited: null, ptsName: '/dev/pts/9', caps: ['flow'] };
control('H_HELLO', helloToWire(hello));
control('H_HELLO after the child exited', helloToWire({ ...hello, exited: { ...exit, code: null, signal: 'SIGHUP', detectedBy: 'proc', error: 'leader gone' } }));
const { caps, ...older } = hello;
control('H_HELLO from a holder before caps', helloToWire({ ...older, procStart: null, child: { pid: 101, procStart: null } }));
control('LFLAG', lflagToWire({ icanon: true, isig: true, echo: false, fgIsChild: true, fg: 101 }));
control('LFLAG with no foreground group', lflagToWire({ icanon: false, isig: false, echo: false, fgIsChild: false, fg: undefined }));
control('EXIT', exit);
control('EXIT with an error', { ...exit, code: 127, error: 'spawn failed' });
control('GAP', { t: 'GAP', from: 1000, to: 5000 });
control('CONSUMED', { t: 'CONSUMED', watchId: 3 });
control('QUERY_FWD', { t: 'QUERY_FWD', id: 1, kind: 'CPR', offset: 77 });
control('RESIZED', { t: 'RESIZED', offset: 9000, cols: 90, rows: 20 });
control('ERR', { t: 'ERR', code: 'BUSY' });
control('ERR with a signal', { t: 'ERR', code: 'FORBIDDEN', sig: 'SIGINT' });
control('ERR overflow', { t: 'ERR', code: 'WRITE_OVERFLOW' });
// ---- pty.sock, from the server: holderclient.js ----
control('ATTACH', { t: 'ATTACH', fromOffset: 0, pid: 200, flow: true });
control('ATTACH from a server before flow', { t: 'ATTACH', fromOffset: 4096, pid: 200, flow: false });
control('ACK', { t: 'ACK', offset: 65536 });
control('SIGNAL', { t: 'SIGNAL', sig: 'SIGTERM' });
control('CLOSE_MASTER', { t: 'CLOSE_MASTER' });
control('RELEASE', { t: 'RELEASE' });
control('QUERY_REPLY', { t: 'QUERY_REPLY', id: 1, bytes: Buffer.from('\x1b[12;1R').toString('base64') });
control('QUERY_REPLY with no answer', { t: 'QUERY_REPLY', id: 2, bytes: '' });
control('QUERY_REPLY of every byte', { t: 'QUERY_REPLY', id: 3, bytes: Buffer.from([...Array(256).keys()]).toString('base64') });
// ---- what nobody knows, and what nobody can read ----
control('a type from the future', { t: 'FUTURE', x: 1, nested: { b: 1, a: 2 } }, { typed: false });
control('no type', { seq: 1 }, { typed: false });
control('a type that is not a string', { t: 5 }, { typed: false });
control('a known type with a field of another type', { t: 'PING', seq: 'x' }, { typed: false });
frame('a type known only to Node', raw(T.CONTROL, '{"t":"PING","seq":1,"seq":2}'), { exact: false });
frame('an escaped lone surrogate', raw(T.CONTROL, String.raw`{"t":"NOTICE","level":"info","code":"X","text":"cut \ud83d"}`), { exact: false });
frame('a lone low surrogate and a pair', raw(T.CONTROL, String.raw`{"t":"X","s":"\udc00😀\\ud800"}`), { typed: false, exact: false });
frame('invalid UTF-8 in a string', raw(T.CONTROL, Buffer.concat([Buffer.from('{"t":"NOTICE","level":"info","code":"X","text":"a'), Buffer.from([0xff, 0xc3]), Buffer.from('"}')])), { exact: false });
// ---- binary frames ----
frame('INPUT', encodeFrame(T.INPUT, Buffer.from('\x1b[A')));
frame('OUTPUT', encodeFrame(T.OUTPUT, Buffer.from('hi ✓')));
frame('empty OUTPUT', encodeFrame(T.OUTPUT, Buffer.alloc(0)));
frame('DATA', encodeFrame(T.DATA, encodeData(2 ** 40 + 5, Buffer.from('xyz'))));
frame('DATA at the last safe offset', encodeFrame(T.DATA, encodeData(Number.MAX_SAFE_INTEGER, Buffer.alloc(0))));
frame('WRITE', encodeFrame(T.WRITE, encodeWrite({ watchId: 7, loneEsc: true, bytes: Buffer.from([0x1b]) })));
frame('WRITE plain', encodeFrame(T.WRITE, encodeWrite({ bytes: Buffer.from('a') })));
frame('WRITE with other flag bits', raw(T.WRITE, Buffer.from([0, 0, 0, 9, 0xfe, 0x61])), { exact: false });
// ---- refused ----
refused('zero length', Buffer.from([0, 0, 0, 0, 1]));
refused('too large', Buffer.from([0, 0x10, 0, 1, 3]));
refused('unknown type', raw(0x7f, 'x'));
refused('unknown type 0x42', raw(0x42, ''));
refused('JSON over 64 KiB', Buffer.from([0, 1, 0, 2, 1]));
refused('not JSON', raw(T.CONTROL, '{nope'));
refused('empty JSON', raw(T.CONTROL, ''));
refused('an array', raw(T.CONTROL, '[1,2]'));
refused('a string', raw(T.CONTROL, '"x"'));
refused('null', raw(T.CONTROL, 'null'));
refused('trailing bytes', raw(T.CONTROL, '{} {}'));
refused('a byte-order mark', raw(T.CONTROL, '﻿{}'));
refused('DATA too short for its head', raw(T.DATA, Buffer.alloc(7)));
refused('WRITE too short for its head', raw(T.WRITE, Buffer.alloc(4)));
refused('an empty DATA frame, refused before its body arrives', Buffer.from([0, 0, 0, 1, T.DATA]));
refused('a good frame, then a short WRITE', Buffer.concat([encodeFrame(T.CONTROL, { t: 'PING', seq: 1 }), raw(T.WRITE, Buffer.alloc(0))]));
badPayload('DATA shorter than 8 bytes', 'data', Buffer.alloc(7));
badPayload('DATA beyond 2^53', 'data', Buffer.from([0, 0x20, 0, 0, 0, 0, 0, 0]));
badPayload('WRITE shorter than 5 bytes', 'write', Buffer.alloc(4));

fs.writeFileSync(path.join(__dirname, 'frames.golden'), `${lines.join('\n')}\n`);

// ---- the runtime layout: every path, for good names and bad ----
const layout = sessionLayout('/run/user/1000/nmux');
const paths = [];
const call = (fn, ...args) => {
  try { paths.push(JSON.stringify({ fn, args, path: layout[fn](...args) })); } catch (e) { paths.push(JSON.stringify({ fn, args, error: e.message })); }
};
const ids = ['abc123', 'A', 'a.b_c-d', `x${'y'.repeat(63)}`, `x${'y'.repeat(64)}`, '', '.hidden', '-x', '..', 'a/b', 'a b', 'tab\t', 'café', 'a\n', '"q"'];
for (const id of ids) for (const fn of ['sessionDir', 'ctlSock', 'ptySock', 'holderLock', 'sessiondLock', 'holderJson', 'agentLink']) call(fn, id);
for (const gen of [0, 1, 42, Number.MAX_SAFE_INTEGER, Number.MAX_SAFE_INTEGER + 1]) call('holderSpec', 'abc123', gen);
call('holderSpec', '..', 1);
for (const comp of ['holder', 'sessiond', 'a.b', '', '../x']) for (const id of ['abc123', 'a/b']) call('logFile', id, comp);
paths.push(JSON.stringify({ fn: 'logDir', args: [], path: layout.logDir }));
fs.writeFileSync(path.join(__dirname, 'layout.golden'), `${paths.join('\n')}\n`);
