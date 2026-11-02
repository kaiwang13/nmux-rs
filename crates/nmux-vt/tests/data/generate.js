'use strict';
// Writes the golden files in this directory by running the Node code, which is the reference: `node tests/data/generate.js`
// from crates/nmux-vt, with ../nmux beside this repository. golden.rs replays them. GOLDEN_SCALE multiplies the number of
// random cases, for a longer run than the one kept here, and the files are then not to be committed.
const fs = require('node:fs');
const path = require('node:path');

const NMUX = path.resolve(__dirname, '../../../../../nmux/src');
const { Lexer } = require(`${NMUX}/vt/lexer.js`);
const S = require(`${NMUX}/vt/seq.js`);
const { ModeState } = require(`${NMUX}/vt/modes.js`);
const { parseMark } = require(`${NMUX}/vt/marks.js`);
const { decodeWin32, decodeKey, decodeInputToken, classify } = require(`${NMUX}/vt/keys.js`);
const { InputTokenizer } = require(`${NMUX}/vt/inputtok.js`);
const { createFakeClock } = require(`${NMUX}/base/clock.js`);

const SCALE = Number(process.env.GOLDEN_SCALE || 1);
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
  return { int: (n) => Math.floor(next() * n), pick: (xs) => xs[Math.floor(next() * xs.length)] };
}

const hex = (b) => Buffer.from(b).toString('hex') || '.';
const text = (s) => (s === undefined || s === null ? '-' : hex(Buffer.from(String(s), 'utf8')));
const B = (s) => Buffer.from(s, 'latin1');
const write = (name, lines) => fs.writeFileSync(path.join(__dirname, name), `${lines.join('\n')}\n`);

/** What the classifiers say about a token, or nothing if they say nothing. */
function classified(t) {
  const dp = S.decPrivate(t);
  const ar = S.absoluteRow(t);
  const sr = S.scrollRegion(t);
  const fields = [
    S.queryKind(t) ?? '-',
    dp ? `${dp.set ? 'set' : 'reset'}:${dp.modes.join(',')}` : '-',
    ar ? `${ar.form}:${ar.row}:${ar.col ?? '-'}` : '-',
    S.isDecsc(t) ? 1 : 0, S.isDecrc(t) ? 1 : 0, S.oscNumber(t) ?? '-',
    S.isEraseLine2(t) ? 1 : 0, S.isCursorDown1(t) ? 1 : 0, S.isBareHome(t) ? 1 : 0,
    sr ? `${sr.top}:${sr.bottom ?? '-'}` : '-', S.isScrollbackHostile(t) ?? '-',
  ];
  return fields.join(' ');
}

function tokenLine(t) {
  return ['t', t.kind, t.start, t.end, hex(t.raw), text(t.prefix || undefined), text(t.params), text(t.intermediates), text(t.final), text(t.data), classified(t)].join(' ');
}

function lexCase(input, chunks) {
  const lines = [`case ${hex(input)} ${chunks.join(',')}`];
  const lx = new Lexer({ startOffset: 1000 });
  let at = 0;
  for (const n of chunks) {
    const r = lx.feed(input.subarray(at, at + n));
    at += n;
    lines.push(...r.tokens.map(tokenLine), `g ${r.groundAfter ? 1 : 0}`);
  }
  lines.push(...lx.flushPartial().map(tokenLine), `o ${lx.offset}`);
  return lines;
}

function lexerGolden() {
  const rnd = prng(12345);
  const alphabet = [E, E, '[', '[', ']', 'P', 'X', '^', '_', 'O', '\\', '\x07', '\x18', '\x1a', '?', '>', '<', '=', ';', ':', '0', '1', '2', '6', 'm', 'H', 'h', 'l', 'n', 'c', 'q', 'K', 'B', 'J', 'r', 's', 'u', 'a', ' ', '$', '(', '#', '\xe4', '\xb8', '\xad', '\xf0', '\x9f', '\xc3', '\xa9', '\xff', '\r', '\n', '\x7f', '\x7e', '\x80'];
  const shapes = [
    () => `${E}[${rnd.pick(['', '?', '>', '<', '='])}${rnd.pick(['', '0', '1', '2', '5', '6', '47', '1047', '1049', '25;2004', '1;1', '12;4', ';9', '38:2::1:2:3', '2026'])}${rnd.pick(['', '', '', '$', ' ', '!'])}${rnd.pick(['m', 'H', 'f', 'd', 'h', 'l', 'n', 'c', 'q', 'p', 't', 'u', 's', 'J', 'K', 'B', 'r', 'S', 'T'])}`,
    () => `${E}]${rnd.pick(['0;t', '2;', '4;1;?', '10;?', '11;?', '12;?', '133;A', '52;c;YQ==', 'x;y', '112', '4;?'])}${rnd.pick(['\x07', `${E}\\`, E])}`,
    () => `${E}P${rnd.pick(['+q544e', '$qm', '>|x', ''])}${E}\\`,
    () => `${E}${rnd.pick(['7', '8', 'c', '=', '>', '(B', '#8', '\\'])}`,
    () => rnd.pick(['text', '\xe4\xb8\xad', '\r\n', ' ']),
  ];
  const lines = [];
  for (let round = 0; round < 300 * SCALE; round++) {
    let s = '';
    if (round % 2) for (let k = 0, n = 10 + rnd.int(50); k < n; k++) s += rnd.pick(alphabet);
    else for (let k = 0, n = 1 + rnd.int(6); k < n; k++) s += rnd.pick(shapes)();
    const input = B(s);
    const chunks = [];
    for (let left = input.length; left > 0;) {
      const n = Math.min(left, 1 + rnd.int(round % 3 ? 9 : 500));
      chunks.push(n);
      left -= n;
    }
    lines.push(...lexCase(input, chunks));
  }
  return lines;
}

function modesGolden() {
  const rnd = prng(777);
  const modes = [1, 6, 7, 9, 12, 25, 45, 47, 66, 67, 1000, 1002, 1003, 1004, 1005, 1006, 1015, 1016, 1047, 1048, 1049, 2004, 2026, 3, 5, 69, 1001, 1007, 2031, 9999];
  const sequences = () => {
    const pair = `${rnd.pick(modes)}${rnd.int(3) ? '' : `;${rnd.pick(modes)}`}`;
    const style = rnd.pick(['', '0', '5', '1;2', ':', '3:4', '5?', ';6', '12;', '007', '65536']);
    return rnd.pick([`${E}[?${pair}h`, `${E}[?${pair}l`, `${E}[?${pair}h`, `${E}c`, `${E}=`, `${E}>`, `${E}[${rnd.int(7)} q`, `${E}[ q`, `${E}[${style} q`, `${E}[?x;${pair}h`, `${E}#8`, 'x']);
  };
  const lines = [];
  for (let round = 0; round < 200 * SCALE; round++) {
    const m = new ModeState();
    let s = '';
    for (let k = 0, n = 1 + rnd.int(12); k < n; k++) s += sequences();
    for (const t of new Lexer().feed(B(s)).tokens) m.apply(t);
    lines.push(`${hex(B(s))} ${modes.map((x) => m.state(x)).join('')} ${modes.map((x) => m.raw(x)).join('')} ${m.cursorStyle ?? '-'} ${m.keypad ? 1 : 0}`);
  }
  return lines;
}

function marksGolden() {
  const rnd = prng(133);
  const value = () => rnd.pick(['ls', 'echo%20%22a%3Bb%25c%22', '100%', '%E4%B8%AD', '%C3%28', '%ff', '%', '%4', '%zz', 'caf\xc3\xa9', '%E4%B8', '/tmp/a%3Bb', '']);
  const part = () => rnd.pick([`cmdline_url=${value()}`, `cwd=${value()}`, 'typed=1', 'typed=0', 'vi=1', 'redraw=0', 'click_events=1', '130', '7', 'x', '=y', '', 'nmux=wrong', 'nmux=tok']);
  const lines = [];
  for (let round = 0; round < 300 * SCALE; round++) {
    const parts = ['133', rnd.pick(['A', 'B', 'C', 'D', 'N', 'P', ''])];
    for (let k = 0, n = rnd.int(5); k < n; k++) parts.push(part());
    if (rnd.int(4)) parts.push('nmux=tok');
    const data = B(parts.join(';'));
    const r = parseMark(data.toString('utf8'), 'tok');
    const m = r && r.mark;
    lines.push(r ? `${hex(data)} ${m.kind} ${m.exit ?? '-'} ${text(m.command)} ${text(m.cwd)} ${m.typed ? 1 : 0} ${m.vi ? 1 : 0} ${hex(r.standard)}` : `${hex(data)} null`);
  }
  return lines;
}

const keyLine = (ev) => [ev.name === undefined ? '-' : text(ev.name), ev.ctrl ? 1 : 0, ev.meta ? 1 : 0, ev.shift ? 1 : 0, ev.option ? 1 : 0, ev.super ? 1 : 0, text(ev.sequence), classify(ev)].join(' ');
const surrogate = (s) => (s ? s.charCodeAt(0).toString(16) : '-');

function keySequences() {
  const rnd = prng(2026);
  const num = () => rnd.pick(['', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '13', '26', '27', '32', '46', '48', '64', '65', '67', '72', '77', '90', '91', '92', '97', '99', '100', '104', '105', '109', '122', '127', '128', '160', '220', '1103', '55296', '56320', '57399', '57414', '57426', '65562', '65536', '4294967296', '4294967322', '9007199254740993', '18446744073709551616', '99999999999999999999999', '1'.repeat(400)]);
  const vk = () => rnd.pick(['8', '9', '13', '18', '27', '32', '33', '34', '35', '36', '37', '38', '39', '40', '45', '46', '48', '57', '65', '90', '112', '115', '116', '123', '124', '220', num()]);
  const out = [];
  const final = () => rnd.pick(['u', '~', '^', '$', 'A', 'B', 'C', 'D', 'E', 'F', 'H', 'Z', 'a', 'e', 'P', 'R', 'S', 'M', 'm', 'q', '_', 'I', 'O', 'c', 'n', 'y']);
  const shapes = [
    () => `${E}[${num()}${final()}`,
    () => `${E}[${num()};${num()}${final()}`,
    () => `${E}[${num()};${num()};${num()}${final()}`,
    () => `${E}[${num()}:${num()};${num()}u`,
    () => `${E}[${num()}:${num()}:${num()};${num()}u`,
    () => `${E}[${num()}::${num()};${num()}${rnd.pick([':1', ':3', ''])}u`,
    () => `${E}[27;${num()};${num()}~`,
    () => `${E}[<${num()};${rnd.pick(['', '-'])}${num()};${rnd.pick(['', '-'])}${num()}${rnd.pick(['M', 'm', 'x'])}`,
    () => `${E}[M${String.fromCharCode(rnd.int(256))}!!`,
    () => `${E}[M${rnd.pick(['\x00', ' ', '`', 'a', '\x7f', 'é', '中', '🙂'])}${rnd.pick(['!', 'é'])}!`,
    () => `${rnd.pick([E, `${E}${E}`, `${E}${E}${E}`])}${rnd.pick(['O', 'N', '[', '[['])}${num()}${rnd.pick(['', `;${num()}`])}${final()}`,
    () => `${E}[1;${num()}${final()}`,
    () => `${E}[${rnd.pick(['1', '11', '15', '2', '3', '4', '5', '6', '7', '8', '20', '24'])}${rnd.pick(['~', '^', '$'])}`,
    () => `${vk()};${num()};${num()};${num()};${num()};${num()}`.replace(/^/, `${E}[`).concat('_'),
    () => `${E}[${vk()};0;${num()};1;${rnd.pick(['0', '1', '2', '3', '4', '8', '9', '12', '16', '17', '24', '25', '28', num()])};${rnd.pick(['', '1', '2', '9', '0', num()])}_`,
    () => `${E}[${num()};;${num()};${num()}_`,
    () => `${E}[;;;;;;_`,
  ];
  for (let b = 0; b < 256; b++) out.push(String.fromCharCode(b), `${E}${String.fromCharCode(b)}`, `${E}${E}${String.fromCharCode(b)}`);
  for (const c of ['é', '中', '🙂', '�', '\u0080', '\u009b', ' ']) out.push(c, `${E}${c}`);
  for (let round = 0; round < 1500 * SCALE; round++) out.push(rnd.pick(shapes)());
  return out;
}

function keysGolden() {
  const lines = [];
  for (const s of keySequences()) {
    const key = decodeKey(s);
    const w = decodeWin32(s, '');
    lines.push(`k ${text(s)} ${keyLine(key)}`);
    if (w) lines.push(`w ${w.sequences.map((q) => text(q)).join(',') || '.'} ${surrogate(w.highSurrogate)}`);
  }
  const rnd = prng(88);
  const code = () => rnd.pick(['55357', '56832', '56833', '55356', '56320', '97', '0', '65', '99']);
  for (let round = 0; round < 100 * SCALE; round++) {
    const state = { highSurrogate: '' };
    for (let k = 0; k < 4; k++) {
      const s = `${E}[${rnd.pick(['0', '65', '18'])};0;${code()};${rnd.pick(['1', '1', '1', '0'])};${rnd.pick(['0', '8', '16', '1'])};${rnd.pick(['1', '2'])}_`;
      const evs = decodeInputToken(s, state);
      lines.push(`i ${text(s)} ${surrogate(state.highSurrogate)} ${evs.map(keyLine).join(' | ') || '.'}`);
    }
    lines.push('e');
  }
  return lines;
}

function inputGolden() {
  const rnd = prng(4242);
  const alphabet = [E, E, '[', 'O', ']', 'P', '\\', '\x07', '1', ';', '5', 'u', '~', '_', 'M', '<', '-', 'a', '\x1a', '\x03', '\xe4', '\xb8', '\xad', '\xf0', '\x9f', '2', '0', ' ', '$'];
  const pieces = [`${E}[200~`, `${E}[201~`, `${E}[20`, `${E}[122;5u`, `${E}[M !!`, `${E}${E}[B`, `${E}${E}`, E, `${E}]0;x\x07`, `${E}Pq${E}\\`, `${E}[<0;-5;3M`, `${E}[<64;-2;-9m`];
  const lines = [];
  const emit = (toks) => { for (const t of toks) lines.push(`t ${t.kind} ${hex(t.bytes)} ${text(t.seq)}`); };
  for (let round = 0; round < 200 * SCALE; round++) {
    const clock = createFakeClock();
    const tok = new InputTokenizer({ clock, onTimerTokens: emit });
    lines.push('case');
    for (let op = 0, n = 1 + rnd.int(8); op < n; op++) {
      const what = rnd.int(10);
      if (what < 7) {
        let s = '';
        for (let k = 0, len = 1 + rnd.int(12); k < len; k++) s += rnd.int(4) ? rnd.pick(alphabet) : rnd.pick(pieces);
        lines.push(`feed ${hex(B(s))}`);
        emit(tok.feed(B(s)));
      } else if (what < 9) {
        const ms = rnd.pick([1, 10, 39, 40, 41, 1499, 1500, 2000]);
        lines.push(`tick ${ms}`);
        clock.tick(ms);
      } else {
        lines.push('close');
        emit(tok.close());
      }
      lines.push(`held ${hex(tok.held)}`);
    }
  }
  const huge = new InputTokenizer({ clock: createFakeClock(), onTimerTokens: emit });
  for (const s of [`${E}]${'a'.repeat(9000)}`, `${E}[${'1'.repeat(300)}m`, `${E}[${'1'.repeat(254)}m`, `${E}[${'1'.repeat(255)}m`, `${E}[${'1'.repeat(256)}`]) {
    lines.push('case', `feed ${hex(B(s))}`);
    emit(huge.feed(B(s)));
    lines.push(`held ${hex(huge.held)}`, 'close');
    emit(huge.close());
    lines.push(`held ${hex(huge.held)}`);
  }
  return lines;
}

write('lexer.golden', lexerGolden());
write('modes.golden', modesGolden());
write('marks.golden', marksGolden());
write('keys.golden', keysGolden());
write('input.golden', inputGolden());
