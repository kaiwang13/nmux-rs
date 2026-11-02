'use strict';
// Writes terminal.golden by running @xterm/headless 6 with the Unicode 11 widths, as the Node server does, on the cases
// below: `node tests/data/generate.js` from crates/nmux-term, with ../nmux beside this repository. differential.rs
// replays every case through nmux-term and compares. GOLDEN_SCALE multiplies the number of random cases, for a longer
// run than the one kept here, and the file is then not to be committed. GOLDEN_ONLY=name prints the state after every
// step of that case instead, to find where a replay goes astray.
//
// A case is a size, a history length and steps: bytes (`b`, `x` for bytes repeated, `c` for a piece of a program's output
// in captures/, which capture.js recorded), a resize (`r`), or a flush of what the lexer holds unfinished (`f`, which
// xterm, having had the bytes all along, does not see). After every step the state is hashed (`h`); at the end it is
// written out in full (`s`). The state is every line of both buffers as cells.js serializes it, with its wrapped flag,
// length and the width of each cell, and the cursor, margins, saved cursor, modes and the count of lines that have left
// the history. A case is set aside when xterm throws on it, as it then parses nothing more, or when a resize leaves its
// screen reading past the end of its list: no emulator can be compared with either.
const fs = require('node:fs');
const path = require('node:path');

const NMUX = path.resolve(__dirname, '../../../../../nmux');
const { Terminal } = require(`${NMUX}/node_modules/@xterm/headless`);
const { Unicode11Addon } = require(`${NMUX}/node_modules/@xterm/addon-unicode11`);
const { serializeRows } = require(`${NMUX}/src/server/output/cells.js`);
const { Lexer } = require(`${NMUX}/src/vt/lexer.js`);

const SCALE = Number(process.env.GOLDEN_SCALE || 1);
const ONLY = process.env.GOLDEN_ONLY || null;
const CAPTURES = path.join(__dirname, 'captures');
const E = '\x1b';

/** mulberry32: the same stream on every run. */
function prng(seed) {
  let a = seed;
  const next = () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  return { int: (n) => Math.floor(next() * n), pick: (xs) => xs[Math.floor(next() * xs.length)], chance: (p) => next() < p };
}

/** A row's text with its controls and backslashes as \xHH, so that a state is one line of text per row. */
const esc = (s) => s.replace(/[\x00-\x1f\x7f\\]/g, (c) => `\\x${c.charCodeAt(0).toString(16).padStart(2, '0')}`);

/** The width of each cell, run-length encoded; a zero-width cell with text in it shows its code point. */
function widths(line) {
  const raw = line._line;
  const out = [];
  let last = null;
  let n = 0;
  for (let x = 0; x < raw.length; x++) {
    const content = raw._data[x * 3];
    const w = content >>> 22;
    const token = w === 0 && (content & 0x3fffff) ? `z${(content & 0x3fffff).toString(16)}` : String(w);
    if (token === last) n += 1;
    else {
      if (last !== null) out.push(n > 1 ? `${last}*${n}` : last);
      last = token;
      n = 1;
    }
  }
  if (last !== null) out.push(n > 1 ? `${last}*${n}` : last);
  return out.join(',') || '-';
}

const bit = (b) => (b ? 1 : 0);

/** Everything compared, one line per item. */
function dump(term, trimmed) {
  const core = term._core;
  const cs = core.coreService;
  const m = cs.decPrivateModes;
  const opts = core.optionsService.rawOptions;
  const mouse = core.coreMouseService;
  const out = [];
  out.push(`size ${term.cols} ${term.rows} ${term.buffer.active.type}`);
  const flags = [cs.modes.insertMode, opts.convertEol, m.applicationCursorKeys, m.origin, m.wraparound, opts.cursorBlink, m.reverseWraparound,
    m.applicationKeypad, m.sendFocus, m.bracketedPasteMode, m.synchronizedOutput, cs.isCursorHidden].map(bit).join('');
  out.push(`modes ${flags} ${mouse.activeProtocol} ${mouse.activeEncoding} ${m.cursorStyle ?? '-'} ${m.cursorBlink === undefined ? '-' : bit(m.cursorBlink)}`);
  out.push(`trimmed ${trimmed}`);
  for (const which of ['normal', 'alternate']) {
    const api = term.buffer[which];
    const buf = which === 'normal' ? core.buffers.normal : core.buffers.alt;
    out.push(`buffer ${which} ${api.length} ${api.baseY} ${api.cursorX} ${api.cursorY} ${buf.scrollTop} ${buf.scrollBottom} ${buf.savedX} ${buf.savedY}`);
    const rows = serializeRows(api, 0, api.length);
    for (let y = 0; y < api.length; y++) {
      const line = api.getLine(y);
      out.push(`${line.isWrapped ? '+' : '.'}${line.length} ${widths(line)} ${esc(rows[y])}`);
    }
  }
  return out;
}

/** Two 32-bit FNV-1a hashes with different starts, as 16 hex digits. */
function hash(lines) {
  const bytes = Buffer.from(lines.join('\n'), 'utf8');
  let a = 0x811c9dc5;
  let b = 0x01000193 ^ 0x5bd1e995;
  for (const x of bytes) {
    a = Math.imul(a ^ x, 0x01000193) >>> 0;
    b = Math.imul(b ^ x, 0x01000193) >>> 0;
  }
  return a.toString(16).padStart(8, '0') + b.toString(16).padStart(8, '0');
}

let pending = null;
process.on('uncaughtException', (e) => {
  if (pending) { const p = pending; pending = null; p.reject(e); return; }
  throw e;
});

/** @param {Terminal} term @param {Buffer} bytes */
function write(term, bytes) {
  return new Promise((resolve, reject) => {
    pending = { reject };
    term.write(bytes, () => { pending = null; resolve(); });
  });
}

/**
 * Runs a case through xterm. Returns the golden lines, or why it cannot be compared: xterm threw, and then parses
 * nothing more, or a resize left its screen reading past the end of its list (see reflow.rs).
 * @param {{name: string, cols: number, rows: number, scrollback: number, steps: Array<{bytes?: Buffer, file?: string, from?: number, to?: number, resize?: [number, number], flush?: boolean}>}} c
 */
async function run(c) {
  const term = new Terminal({ cols: c.cols, rows: c.rows, scrollback: c.scrollback, allowProposedApi: true, logLevel: 'off' });
  term.loadAddon(new Unicode11Addon());
  term.unicode.activeVersion = '11';
  const core = term._core;
  let trimmed = 0;
  let watched = null;
  const watch = () => {
    const n = core.buffers.normal;
    if (n === watched) return;
    if (watched) trimmed += watched.lines.length;
    watched = n;
    n.lines.onTrim((k) => { trimmed += k; });
  };
  watch();
  core.buffers.onBufferActivate(() => watch());
  const lines = [`case ${c.name} ${c.cols} ${c.rows} ${c.scrollback}`];
  for (const [i, step] of c.steps.entries()) {
    if (step.resize) {
      term.resize(step.resize[0], step.resize[1]);
      lines.push(`r ${step.resize[0]} ${step.resize[1]}`);
    } else if (step.flush) {
      lines.push('f');
    } else if (step.repeat) {
      const bytes = Buffer.concat(Array.from({ length: step.repeat.count }, () => step.repeat.unit));
      try { await write(term, bytes); } catch { return 'threw'; }
      lines.push(`x ${step.repeat.unit.toString('hex')} ${step.repeat.count}`);
    } else if (step.file) {
      const bytes = fs.readFileSync(path.join(CAPTURES, step.file)).subarray(step.from, step.to);
      try { await write(term, bytes); } catch { return 'threw'; }
      lines.push(`c ${step.file} ${step.from} ${step.to}`);
    } else {
      try { await write(term, step.bytes); } catch (e) { if (ONLY) console.log(e.stack); return 'threw'; }
      lines.push(`b ${step.bytes.toString('hex') || '.'}`);
    }
    // xterm's screen reads past the end of its list: see reflow.rs
    const n = term.buffer.normal;
    const a = term.buffer.alternate;
    if (n.length < n.baseY + term.rows || (a.length > 0 && a.length < a.baseY + term.rows)) return `broke at step ${i}, scrollback ${c.scrollback}`;
    const state = dump(term, trimmed);
    if (ONLY === c.name) console.log(`--- after step ${i}: ${lines[lines.length - 1].slice(0, 120)}\n${state.join('\n')}`);
    lines.push(`h ${hash(state)}`);
  }
  for (const l of dump(term, trimmed)) lines.push(`s ${l}`);
  lines.push('end');
  term.dispose();
  return lines;
}

const B = (s) => Buffer.from(s, 'latin1');
const U = (s) => Buffer.from(s, 'utf8');

/** Hand-made cases: every sequence the emulator acts on, and the edges of each. */
function synthetic() {
  const cases = [];
  const add = (name, steps, { cols = 10, rows = 5, scrollback = 20 } = {}) => {
    cases.push({ name, cols, rows, scrollback, steps: steps.map((s) => (typeof s === 'string' ? { bytes: U(s) } : s)) });
  };
  const bytes = (b) => ({ bytes: B(b) });
  const resize = (cols, rows) => ({ resize: [cols, rows] });
  const flush = { flush: true };
  const fill = (n, cols = 10) => Array.from({ length: n }, (_, i) => `line${i}`.slice(0, cols)).join('\r\n');

  // text, wrapping and scrolling
  add('text', ['hello\r\nworld']);
  add('wrap', ['abcdefghijKLMNOPQRSTuvw']);
  add('exact-width-then-crlf', ['abcdefghij\r\nx']);
  add('exact-width-then-more', ['abcdefghij', 'k']);
  add('pending-wrap-then-cr', ['abcdefghij\rX']);
  add('pending-wrap-then-bs', ['abcdefghij\bX']);
  add('nowrap', [`${E}[?7labcdefghijklmnop${E}[?7h`, 'q']);
  add('nowrap-wide', [`${E}[?7labcdefghi中x`]);
  add('scroll', [fill(12)]);
  add('scroll-limit', [fill(40)], { scrollback: 5 });
  add('no-scrollback', [fill(12)], { scrollback: 0 });
  add('lf-vt-ff', ['a\nb\x0bc\x0cd']);
  add('lnm', [`${E}[20ha\nb\nc${E}[20l\nd`]);
  add('cr-bs', ['abc\rX\b\bY\b\b\b\bZ']);
  // wide and combining characters
  add('wide', ['中文字符号']);
  add('wide-at-edge', ['abcdefghi中x']);
  add('wide-at-edge-2', ['abcdefgh中x']);
  add('wide-overwrite-half', [`中文${E}[1;2Hx${E}[1;3Hy`]);
  add('wide-overwrite-left', [`中文${E}[1;1Hx`]);
  add('combining', ['e\u0301a\u0301\u0302 x\u20d7']);
  add('combining-start', ['\u0301a\r\u0301b']);
  add('combining-wide', ['中\u0301x']);
  add('combining-at-edge', ['abcdefghij\u0301k']);
  add('combining-after-pending-reset', [`abcdefghij${E}7\u0301x`]);
  add('emoji', ['😀👍🏽 🇯🇵x']);
  add('astral-combining', ['a\u{1d167}b']);
  add('cjk-wrap-many', ['中文中文中文中文中文中文中文中文中文中文中文中文']);
  add('wide-region-nowrap', [`${E}[?7l中文中文中文中文${E}[?7h`]);
  // invalid UTF-8 and C1 controls spelled in UTF-8
  add('invalid-utf8', [bytes('a\xffb\xc3c\xe2\x82d\xc0\x80e\xed\xa0\x80f\xef\xbb\xbfg\xf5\x80\x80\x80h')]);
  add('c1-nel', [bytes('ab\xc2\x85cd')]);
  add('c1-ind-hts', [bytes('ab\xc2\x84cd\xc2\x88\r\tX')]);
  add('c1-csi', [bytes('a\xc2\x9b31mred\xc2\x9b0m.')]);
  add('c1-osc', [bytes('a\xc2\x9d8;;http://x\x07link\xc2\x9d8;;\xc2\x9c.')]);
  add('c1-dcs', [bytes('a\xc2\x90q#0\x1b\\b')]);
  add('c1-sos-pm-apc', [bytes('a\xc2\x98xx\xc2\x9cb\xc2\x9eyy\xc2\x9cc\xc2\x9fzz\xc2\x9cd')]);
  add('c1-inside-osc', [bytes(`a${E}]0;ti\xc2\x85tle\x07b`)]);
  add('c1-inside-csi', [bytes(`a${E}[3\xc2\x851mb`)]);
  // tabs
  add('tabs', ['\ta\tb\tc', '\r\n\t\t\t\tX']);
  add('tab-stops', [`${E}[3G${E}H${E}[7G${E}H\r\tA\tB\tC${E}[3g\r\tD${E}[g`]);
  add('tab-cht-cbt', [`${E}[2IA${E}[ZB${E}[9IC${E}[9ZD`], { cols: 40 });
  add('tab-at-edge', ['abcdefghij\tX']);
  add('tabs-resize', [`${E}[5G${E}H`, resize(30, 5), '\r\t\t\t\tX', resize(6, 5), '\r\n\t\tY']);
  // cursor movement
  add('cursor-moves', [`${E}[3;4Hx${E}[Ay${E}[2Bz${E}[3Cw${E}[2Dv${E}[Eu${E}[Ft${E}[6Gs${E}[2;8fr${E}[4dq${E}[ep${E}[3\`o${E}[2an`]);
  add('cursor-defaults', [`${E}[5;5H${E}[0Ax${E}[0Cy${E}[0;0Hz${E}[;5Hw${E}[5;Hv`]);
  add('cursor-far', [`${E}[999;999Hx${E}[999Ay${E}[999Dz${E}[2147483647Cw`]);
  add('cursor-down-outside-region', [`${E}[2;3r${E}[5;1H${E}[10Ax${E}[1;1H${E}[10By`]);
  // margins and origin mode
  add('region-lf', [`${E}[2;4r${E}[4;1Ha\nb\nc\nd`, `${E}[r${E}[5;1H\n\ne`]);
  add('region-ri', [fill(5), `${E}[2;4r${E}[2;1H${E}MX${E}M${E}MY`]);
  add('region-top-scrolls-into-history', [fill(5), `${E}[1;3r${E}[3;1H\n\n\nZ`]);
  add('origin-mode', [`${E}[2;4r${E}[?6h${E}[1;1HA${E}[9;1HB${E}[2;5HC${E}[3GD${E}[AE${E}[BF${E}[?6lG`]);
  add('origin-cha-moves-down', [`${E}[3;5r${E}[?6h${E}[2;2Hx${E}[5Gy${E}[2az`], { rows: 8 });
  add('region-invalid', [`${E}[4;2rX${E}[3;3rY${E}[0;0rZ${E}[2;99rW`]);
  add('scroll-up-down', [fill(5), `${E}[2S${E}[1T${E}[2;4r${E}[3S${E}[44m${E}[2T${E}[m`]);
  add('scroll-huge', [fill(5), `${E}[2;4r${E}[99999S${E}[r${E}[99T`]);
  add('insert-delete-lines', [fill(5), `${E}[2;1H${E}[2L${E}[4;1H${E}[M${E}[2;4r${E}[3;1H${E}[9L${E}[5;1H${E}[L`]);
  add('il-dl-outside-region', [fill(5), `${E}[2;3r${E}[5;1H${E}[Lx${E}[Mz`]);
  // erasing
  add('erase-display', [fill(5), `${E}[3;5H${E}[J`, `${E}[2;3H${E}[1J`, 'X']);
  add('erase-display-2', [fill(5), `${E}[41m${E}[2J${E}[mX`]);
  add('erase-display-3', [fill(12), `${E}[3J`, 'X']);
  add('erase-display-1-bottom-right', [fill(9), `${E}[5;10H${E}[1J`, 'X']);
  add('erase-display-1-wrapped', ['abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOP', `${E}[2;10H${E}[1J`]);
  add('erase-line', ['abcdefghij\r\nabcdefghij\r\nabcdefghij', `${E}[1;5H${E}[K${E}[2;5H${E}[1K${E}[3;5H${E}[2K`]);
  add('erase-line-pending-wrap', ['abcdefghij', `${E}[K`, 'x']);
  add('erase-chars', ['abcdefghij', `${E}[1;3H${E}[3X${E}[1;9H${E}[99X`, `${E}[42m${E}[2;1H${E}[4X`]);
  add('erase-wide-halves', ['中文字符号', `${E}[1;2H${E}[2X`, `\r\n中文字符号${E}[2;4H${E}[K`]);
  add('selective-erase', [`ab${E}[1"qcd${E}[0"qef${E}[1;1H${E}[?2K${E}[2;1Hgh${E}[1"qij${E}[2"q${E}[?J`]);
  add('erase-bg', [`${E}[44m${E}[2;3H${E}[K${E}[3;1H${E}[1K${E}[48;5;200m${E}[4;4H${E}[2X${E}[m`]);
  // characters in and out
  add('insert-delete-chars', ['abcdefghij', `${E}[1;3H${E}[2@${E}[1;6H${E}[3P`, `\r\n0123456789${E}[2;5H${E}[99@`, `${E}[3;1Hxyz${E}[3;2H${E}[99P`]);
  add('insert-delete-wide', ['中文字符号', `${E}[1;2H${E}[@`, `\r\n中文字符号${E}[2;3H${E}[P`, `\r\nabcdefgh中${E}[3;1H${E}[@`]);
  add('scroll-left-right', [fill(5), `${E}[2;4r${E}[3;1H${E}[2 @${E}[ A${E}[r${E}[5;1H${E}[3 A`]);
  add('insert-delete-columns', [fill(5), `${E}[2;4r${E}[3;3H${E}[2'}${E}[4;2H${E}['~`]);
  add('insert-mode', [`abcdef${E}[1;3H${E}[4hXY中${E}[4lZ`, `\r\n0123456789${E}[2;9H${E}[4h中${E}[4l`]);
  add('insert-mode-wrap', [`${E}[4habcdefghijkl${E}[4l`]);
  // attributes
  add('sgr-flags', [`${E}[1mb${E}[2md${E}[3mi${E}[4mu${E}[5mk${E}[7mr${E}[8mh${E}[9ms${E}[53mo${E}[m.`]);
  add('sgr-off', [`${E}[1;2;3;4;5;7;8;9;53ma${E}[22mb${E}[23mc${E}[24md${E}[25me${E}[27mf${E}[28mg${E}[29mh${E}[55mi${E}[0mj`], { cols: 40 });
  add('sgr-colors', [`${E}[31ma${E}[42mb${E}[91mc${E}[102md${E}[39me${E}[49mf${E}[38;5;123mg${E}[48;5;7mh${E}[38;2;1;2;3mi${E}[48;2;250;0;255mj${E}[m`], { cols: 20 });
  add('sgr-colons', [`${E}[38:2::10:20:30ma${E}[38:2:10:20:30mb${E}[48:5:200mc${E}[38:5mn${E}[58:2::1:2:3md${E}[59me${E}[38;2;1;2mf${E}[m`], { cols: 20 });
  add('sgr-underline-styles', [`${E}[4:3ma${E}[4:0mb${E}[21mc${E}[24md${E}[4:9me${E}[4:mf${E}[m`]);
  add('sgr-rgb-then-256', [`${E}[38;2;1;2;3m${E}[38;5;7ma${E}[31mb${E}[38;2;9;9;9m${E}[91mc${E}[m`]);
  add('sgr-many-params', [`${E}[${'1;'.repeat(40)}31ma${E}[${';'.repeat(40)}mb${E}[38;5;${'9'.repeat(20)}mc${E}[m`]);
  add('sgr-unknown', [`${E}[6;10;11;20;26;50;60;100;108ma${E}[m`]);
  add('hyperlink', [`${E}]8;;http://example.com${E}\\link${E}]8;;${E}\\ plain`]);
  add('hyperlink-sgr0', [`${E}]8;id=1;http://x\x07a${E}[0mb${E}[1mc${E}]8;;\x07d`]);
  add('hyperlink-variants', [`${E}]8;id=1;\x07a${E}]8;\x07b${E}]8 ;x;y\x07c${E}]8;;y\x07d${E}[!pe`]);
  add('hyperlink-decrc', [`${E}[4m${E}7${E}[24m${E}]8;;u\x07${E}]8;;\x07${E}8a${E}[mb${E}]8;;u\x07${E}7${E}]8;;\x07${E}8c`]);
  // saving and restoring
  add('decsc-decrc', [`${E}[2;3H${E}[1;31m${E}7${E}[m${E}[4;6Hx${E}8y`, `${E}[5;1H\n\n\n${E}8z`]);
  add('csi-s-u', [`${E}[2;3H${E}[s${E}[4;6Hx${E}[uy`]);
  add('decrc-unsaved', [`${E}[3;3Hx${E}8y`]);
  // character sets
  add('charsets', [`${E}(0lqk${E}(Bx${E})0\x0elqk\x0fy${E}(Az#${E}(B#`]);
  add('charset-shifts', [`${E}*0${E}+A${E}n\`a${E}o#${E}|#${E}}a${E}~a\x0fa${E}%Gq`]);
  add('charset-decsc', [`${E}(0${E}7${E}(Bq${E}8q${E}[?2hq`]);
  add('charsets-national', [`${E}(4@[${E}(C[${E}(R@${E}(Q^${E}(K~${E}(Y\`${E}(E@${E}(Z[${E}(H@${E}(=_${E}(U[${E}/0[${E}(B`], { cols: 20 });
  // REP
  add('rep', [`a${E}[5b`, `\r\n中${E}[2b`, `\r\ne\u0301${E}[3b`, `\r\nx\r${E}[3b`, `\r\nz${E}[1;31m${E}[b`]);
  add('rep-wrap', [`ab${E}[25b`]);
  add('rep-after-malformed', [`q${E}[?1;?m${E}[3b`]);
  // the alternate screen
  add('alt-1049', [`main${E}[2;3H${E}[?1049halt${E}[3;4Hx`, `${E}[?1049l!`]);
  add('alt-47', [`main${E}[?47halt${E}[?47lback${E}[?1047halt2${E}[?1047l`]);
  add('alt-nested', [`a${E}[?1049hb${E}[?1049hc${E}[?1049ld${E}[?1049le`]);
  add('alt-scroll', [`${E}[?1049h${fill(9)}`, `${E}[?1049l`]);
  add('alt-1048', [`${E}[2;2H${E}[?1048h${E}[4;4H${E}[?1048lx`]);
  add('alt-bg', [`${E}[44m${E}[?1049h${E}[mx${E}[?1049l`]);
  add('alt-resize', [`main\r\nlines${E}[?1049h${fill(3)}`, resize(6, 3), 'x', resize(14, 7), 'y', `${E}[?1049l`, resize(10, 5)]);
  add('alt-after-rows-shrink', [`${E}[?1049h${E}[?1049l`, resize(10, 3), `${E}[?1049h${fill(8)}`, resize(10, 6), 'z']);
  add('alt-shrink-keeps-length', [`${E}[?1049habcdefghij`, resize(5, 5), 'x', resize(7, 5), 'y']);
  // resets
  add('ris', [`${fill(8)}${E}[?25l${E}[4h${E}[?6h${E}[1;31m${E}[2 q${E}[?1000h${E}c`, 'after']);
  add('ris-in-alt', [`${E}[?1049hxx${E}c`, 'y']);
  add('decstr', [`${E}[?25l${E}[4h${E}[?7l${E}[2;4r${E}[1;31m${E}(0${E}[5 q${E}[?1h${E}[!p`, 'q\r\nabcdefghijklm']);
  add('decaln', [`abc${E}#8`, `${E}[3;3Hx`]);
  add('decaln-origin', [fill(9), `${E}[2;4r${E}[?6h${E}#8`]);
  add('decaln-origin-alt', [`${E}[?1049h${E}[2;4r${E}[?6h${E}#8`]);
  add('decaln-origin-full-history', [fill(30), `${E}[3;4r${E}[?6h${E}#8`], { scrollback: 5 });
  // modes
  add('modes-private', [`${E}[?1;6;7;12;25;45;66;1004;2004;2026h${E}[?1006h${E}[?1002h`, `${E}[?9h${E}[?1016h`, `${E}[?1;7;45;1004l${E}[?1003h${E}[?1003l${E}[?1016l`]);
  add('modes-ansi', [`${E}[4;20h`, `${E}[4l`, `${E}[2;12;20l`]);
  add('decscusr', [`${E}[3 q`, `${E}[6 q`, `${E}[0 q`, `${E}[ q`, `${E}[7 q`]);
  add('keypad', [`${E}=`, `${E}>`, `${E}[?66h`]);
  add('cursor-hidden-ris', [`${E}[?25l${E}c`]);
  // sequences the lexer and xterm split differently
  add('malformed-csi', [`a${E}[1;?mb${E}[$1mc${E}[?1?hd${E}[1 2me`]);
  add('malformed-keeps-join', [`e${E}[?1;?m\u0301`]);
  add('c0-in-csi', [`ab${E}[1\n2mx${E}[3\r1my${E}[2\x08Cz`]);
  add('c0-in-esc', [`a${E}\n7b${E}(\r0q`]);
  add('ss3', [`a${E}OAb${E}O~c${E}O\x01d`]);
  add('del', [`a\x7fb${E}[\x7f1mc${E}\x7f7d${E}]0;\x7f\x07e`]);
  add('can-sub', [`a${E}[1\x18mb${E}]0;t\x18c${E}P1$q\x1ad${E}[2\x1aJe`]);
  add('esc-in-csi', [`a${E}[1${E}[31mb`]);
  add('non-ascii-in-sequences', [`a${E}[3éb${E}é7c${E}(é0d`]);
  add('dcs-strings', [`a${E}P1$qm${E}\\b${E}P+q544e${E}\\c${E}Pé0q${E}\\d`]);
  add('dcs-c0', [`a${E}P1$\nq\rm${E}\\b`]);
  add('sos-pm-apc', [`a${E}Xsos${E}\\b${E}^pm${E}\\c${E}_apc${E}\\d${E}_é${E}\\e`]);
  add('osc-terminators', [`a${E}]0;one\x07b${E}]2;two${E}\\c${E}]0;three${E}[1md${E}]0;\x05x\x07e`]);
  add('osc-long', [`a${E}]0;${'x'.repeat(5000)}\x07b`]);
  add('st-alone', [`a${E}\\b`]);
  add('partial-csi', [`ab${E}[3`, flush, '1mX', `${E}[`, flush, `m${E}`, flush, '[1mY']);
  add('partial-utf8', [bytes('a\xe2\x82'), flush, bytes('\xacb\xe2'), flush, bytes('x')]);
  add('partial-utf8-xterm-loses', [bytes('a\xe2\x80'), flush, bytes('\xa6z')]);
  add('partial-osc', [`a${E}]8;;htt`, flush, `p://x\x07link${E}]8;;\x07.`]);
  // resizes
  add('resize-narrower', ['abcdefghijklmnopqrstuvwxyz\r\nshort', resize(6, 5), 'X']);
  add('resize-wider', ['abcdefghijklmnopqrstuvwxyz\r\nshort', resize(16, 5), 'X']);
  add('resize-narrow-then-wide', ['abcdefghijklmnopqrstuvwxyz\r\nshort\r\nmore text here', resize(4, 5), resize(13, 5), resize(10, 5), 'X']);
  add('resize-cursor-in-wrapped', ['abcdefghijklmnopqrstuvwxyz', resize(6, 5), 'X', resize(20, 5), 'Y']);
  add('resize-cursor-moved-up', ['abcdefghijklmnopqrstuvwxyz\r\nshort', `${E}[1;1H`, resize(5, 5), 'X', resize(25, 5), 'Y']);
  add('resize-rows', [fill(12), resize(10, 3), 'x', resize(10, 8), 'y', resize(10, 2)]);
  add('resize-rows-cursor-top', [fill(3), `${E}[1;1H`, resize(10, 2), 'x', resize(10, 9)]);
  add('resize-history-full', [fill(30), resize(5, 5), resize(12, 3), resize(10, 6)], { scrollback: 8 });
  add('resize-wide-chars', ['中文字符号中文字符号中文', resize(5, 5), resize(7, 5), resize(3, 5), resize(10, 5)]);
  add('resize-wide-at-edge', ['abcdefghi中文字符号', resize(9, 5), resize(11, 5), resize(10, 5)]);
  add('resize-combining', ['e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301e\u0301', resize(5, 5), resize(15, 5)]);
  add('resize-bg-cells', [`${E}[44m${E}[2K${E}[m${E}[2;1Habcdefghijklmn`, resize(5, 5), resize(12, 5)]);
  add('resize-pending-wrap', ['abcdefghij', resize(12, 5), 'X']);
  add('resize-margins', [`${E}[2;4r${E}[?6h`, resize(10, 7), 'x\r\n\r\n\r\n\r\n\r\n\r\ny']);
  add('resize-saved-cursor', [fill(8), `${E}[3;7H${E}7`, resize(4, 5), `${E}8x`, resize(20, 7), `${E}8y`]);
  add('resize-tiny', ['abcdef', resize(1, 1), 'x', resize(0, 0), 'yz', resize(10, 5)]);
  add('resize-same', ['abc', resize(10, 5), 'x']);
  add('resize-empty-wrapped-last', ['abcdefghij\x1b[K\n', resize(5, 5), resize(10, 5)]);
  add('resize-nmux-init', [`${'\r\n'.repeat(5)}${E}[H`, 'prompt$ ls -la /some/long/directory/name', resize(20, 5), 'x', resize(8, 4)]);
  add('resize-in-sequence', [`${E}[3`, resize(8, 5), '1mred']);
  // longer than the lexer holds (HOLD_BYTES): it lets them go in pieces
  const many = (unit, count) => ({ repeat: { unit: B(unit), count } });
  add('overlong-osc-link', [`a${E}]8;;http://`, many('x'.repeat(64), 20000), `\x07link${E}]8;;\x07.`]);
  add('overlong-dcs', [`a${E}Pq`, many('#0;2;0;0;0#0!40~-', 80000), `${E}\\b`]);
  add('overlong-apc-unended', [`a${E}_`, many('data ', 250000), 'é then text']);
  return cases;
}

/** Random streams of the sequences above, with resizes between tokens. */
function random(count) {
  const rnd = prng(2026);
  const sizes = [[10, 5], [12, 4], [7, 6], [20, 3], [4, 4], [16, 8], [2, 2], [30, 10]];
  const pieces = [
    () => rnd.pick(['abc', 'hello world', 'x', ' ', '0123456789', 'longer text that wraps around', 'é', '中', '中文', '😀', 'e\u0301', '\u0301', '\u200b', 'ａ', 'ä', '\u{1d167}']),
    () => rnd.pick(['\r', '\n', '\r\n', '\b', '\t', '\x07', '\x0e', '\x0f', '\x0b', '\x00', '\x7f']),
    () => `${E}[${rnd.pick(['', '0', '1', '2', '3', '5', '9', '12', '40', '999', '1;1', '2;5', '3;3', ';4'])}${rnd.pick(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'P', 'S', 'T', 'X', 'Z', '`', 'a', 'b', 'd', 'e', 'f', 'g', '@', 'r', 's', 'u'])}`,
    () => `${E}[${rnd.pick(['?', ''])}${rnd.pick(['1', '4', '6', '7', '20', '25', '45', '47', '1047', '1048', '1049', '2004', '1000;1006', '2026'])}${rnd.pick(['h', 'l'])}`,
    () => `${E}[${rnd.pick(['0', '1', '4', '7', '31', '42', '93', '104', '38;5;99', '48;2;1;2;3', '4:3', '1;2;3;4;5;7;8;9;53', '22', '24', '27', '39', '49', ''])}m`,
    () => `${E}${rnd.pick(['7', '8', 'D', 'E', 'H', 'M', 'c', '=', '>', '(0', '(B', ')0', '#8', 'n', 'o', '\\', 'OA'])}`,
    () => `${E}[${rnd.pick(['', '2', '0', '1'])}${rnd.pick([' @', ' A', "'}", "'~", '"q', '!p', ' q'])}`,
    () => `${E}]${rnd.pick(['0;title', '8;;http://x', '8;;', '2;t'])}${rnd.pick(['\x07', `${E}\\`])}`,
    () => rnd.pick([`${E}[`, `${E}[1`, `${E}`, `${E}]0;`, '\u0085', '\u009b1m', `${E}[1;?m`, `${E}P$qm${E}\\`, `${E}_x${E}\\`, '\x18', '\x1a']),
  ];
  const cases = [];
  for (let n = 0; n < count; n++) {
    const [cols, rows] = rnd.pick(sizes);
    const scrollback = rnd.pick([0, 3, 10, 50]);
    let text = '';
    const want = 20 + rnd.int(60);
    for (let i = 0; i < want; i++) text += rnd.pick(pieces)();
    const bytes = Buffer.from(text, 'utf8');
    const starts = [];
    const lx = new Lexer({ startOffset: 0 });
    for (const t of lx.feed(bytes).tokens) starts.push(t.start);
    const cuts = [...new Set(Array.from({ length: rnd.int(4) }, () => rnd.pick(starts)))].filter((s) => s > 0).sort((a, b) => a - b);
    const steps = [];
    let at = 0;
    for (const cut of cuts) {
      steps.push({ bytes: bytes.subarray(at, cut) });
      if (rnd.chance(0.2)) steps.push({ flush: true });
      else {
        const [c, r] = rnd.pick(sizes);
        steps.push({ resize: [c + rnd.int(3), r + rnd.int(3)] });
      }
      at = cut;
    }
    steps.push({ bytes: bytes.subarray(at) });
    cases.push({ name: `random-${n}`, cols, rows, scrollback, steps });
  }
  return cases;
}

/** Streams of what full-screen programs do: margins, origin mode, insert mode, lines in and out, wide characters at the
 * edges, the alternate screen, and more resizes, with the text wrapping over them. */
function random2(count) {
  const rnd = prng(4096);
  const sizes = [[10, 5], [9, 7], [13, 4], [6, 6], [24, 8], [3, 3]];
  const text = () => rnd.pick(['ab', 'wrap me around please', '中文字', 'x中', 'e\u0301\u0302', '😀😀', 'abcdefghijklmnopqrstuvwxyz0123456789', ' ', 'Ａ', '\t', 'é']);
  const pieces = [
    text, text, text,
    () => rnd.pick(['\r\n', '\n', '\r', '\b', '\b\b', '\t', '\x1bD', '\x1bE', '\x1bM', '\x0b']),
    () => `${E}[${1 + rnd.int(8)};${1 + rnd.int(14)}${rnd.pick(['H', 'f'])}`,
    () => `${E}[${rnd.int(5)}${rnd.pick(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'd', 'e', 'a', '`', 'I', 'Z'])}`,
    () => `${E}[${1 + rnd.int(4)};${2 + rnd.int(7)}r`,
    () => `${E}[r`,
    () => `${E}[?6${rnd.pick(['h', 'l'])}`,
    () => `${E}[?7${rnd.pick(['h', 'l', 'h'])}`,
    () => `${E}[4${rnd.pick(['h', 'l', 'l'])}`,
    () => `${E}[?45${rnd.pick(['h', 'l'])}`,
    () => `${E}[${rnd.int(4)}${rnd.pick(['L', 'M', 'S', 'T', '@', 'P', 'X', 'J', 'K', 'b', ' @', ' A', "'}", "'~"])}`,
    () => `${E}[?${rnd.int(3)}${rnd.pick(['J', 'K'])}`,
    () => `${E}[${rnd.pick(['1', '0', '2'])}"q`,
    () => `${E}[${rnd.pick(['0', '1;4', '31;42', '7', '38;5;3', '48;2;9;8;7', '4:2', '53', '22;24'])}m`,
    () => `${E}${rnd.pick(['7', '8', '#8', '(0', '(B', 'H', 'c'])}`,
    () => `${E}[${rnd.pick(['', '3', '0'])}g`,
    () => `${E}[?${rnd.pick(['1049', '47', '1047', '1048'])}${rnd.pick(['h', 'l'])}`,
    () => `${E}]8;;${rnd.pick(['http://x', ''])}\x07`,
    () => `${E}[s`, () => `${E}[u`, () => `${E}[20${rnd.pick(['h', 'l', 'l'])}`,
  ];
  const cases = [];
  for (let n = 0; n < count; n++) {
    const [cols, rows] = rnd.pick(sizes);
    const scrollback = rnd.pick([0, 2, 5, 30, 100]);
    let stream = '';
    const want = 30 + rnd.int(120);
    for (let i = 0; i < want; i++) stream += rnd.pick(pieces)();
    const bytes = Buffer.from(stream, 'utf8');
    const starts = [];
    const lx = new Lexer({ startOffset: 0 });
    for (const t of lx.feed(bytes).tokens) starts.push(t.start);
    const cuts = [...new Set(Array.from({ length: rnd.int(8) }, () => rnd.pick(starts)))].filter((x) => x > 0).sort((a, b) => a - b);
    const steps = [];
    let at = 0;
    for (const cut of cuts) {
      steps.push({ bytes: bytes.subarray(at, cut) });
      const [c, r] = rnd.pick(sizes);
      steps.push({ resize: [c + rnd.int(4), r + rnd.int(4)] });
      at = cut;
    }
    steps.push({ bytes: bytes.subarray(at) });
    cases.push({ name: `screen-${n}`, cols, rows, scrollback, steps });
  }
  return cases;
}

/** Real programs, captured by capture.js: each file has a manifest of its resizes. */
function captured() {
  const manifest = path.join(CAPTURES, 'manifest.json');
  if (!fs.existsSync(manifest)) return [];
  const cases = [];
  for (const c of JSON.parse(fs.readFileSync(manifest, 'utf8'))) {
    const size = fs.statSync(path.join(CAPTURES, c.file)).size;
    const steps = [];
    let at = 0;
    for (const ev of c.events) {
      if (ev.at > at) { steps.push({ file: c.file, from: at, to: ev.at }); at = ev.at; }
      steps.push({ resize: ev.resize });
    }
    // in pieces, so that a difference is found near where it starts
    const piece = Math.max(4096, Math.ceil((size - at) / 8));
    for (; at < size; at += piece) steps.push({ file: c.file, from: at, to: Math.min(size, at + piece) });
    cases.push({ name: c.name, cols: c.cols, rows: c.rows, scrollback: c.scrollback ?? 200, steps });
  }
  return cases;
}

(async () => {
  const all = [...synthetic(), ...random(Math.round(150 * SCALE)), ...random2(Math.round(100 * SCALE)), ...captured()];
  const out = [];
  const dropped = [];
  for (const c of all) {
    if (ONLY && c.name !== ONLY) continue;
    const lines = await run(c);
    if (typeof lines === 'string') { dropped.push(`${c.name} (${lines})`); continue; }   // xterm threw, or left its buffer inconsistent
    out.push(...lines);
  }
  if (ONLY) return;
  fs.writeFileSync(path.join(__dirname, 'terminal.golden'), `${out.join('\n')}\n`);
  console.log(`${all.length - dropped.length} cases written${dropped.length ? `; set aside, as xterm threw or broke its buffer: ${dropped.join(', ')}` : ''}`);
})();
