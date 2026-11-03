'use strict';
// Writes question.golden by asking Node's readline the picker's question, as `pick` in ../nmux's src/cli/main.js asks it at a
// terminal, and giving it keys: run `node tests/data/question.js` from crates/nmux-client. question.rs replays it.
// QUESTION_COUNT, QUESTION_SEED and QUESTION_OUT make another, larger set.
//
// Each line is a question: its prompt, the terminal's width (0 when it gives none), whether TERM is dumb, and what was read
// in chunks of bytes, in hex, where null is a pause long enough for a lone ESC to count as the Escape key. With it are what
// readline wrote, and the answer, null when there was none: given up, or still asking when the keys ran out.
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const { EventEmitter } = require('node:events');
const { PassThrough } = require('node:stream');

const PROMPT = 'Session (Enter for 1): ';
const sleep = (/** @type {number} */ ms) => new Promise((r) => setTimeout(r, ms));
const hex = (/** @type {string} */ s) => Buffer.from(s, 'utf8').toString('hex');

/** @param {{prompt: string, columns: number, dumb: boolean, input: Array<string|null>}} c */
async function ask(c) {
  process.env.TERM = c.dumb ? 'dumb' : 'xterm-256color';
  const stdin = Object.assign(new PassThrough(), { isTTY: true, isRaw: false, setRawMode(/** @type {boolean} */ m) { stdin.isRaw = m; return stdin; } });
  let out = '';
  const stdout = Object.assign(new EventEmitter(), { isTTY: true, columns: c.columns || undefined, write(/** @type {string} */ s) { out += s; return true; } });
  // the picker's own 500 ms, made short so that a pause need not be long
  const rl = readline.createInterface({ input: stdin, output: /** @type {any} */ (stdout), escapeCodeTimeout: 5 });
  /** @type {string|null} */
  let answer = null;
  let closed = false;
  rl.question(c.prompt, (given) => { answer = given; rl.close(); });
  rl.once('close', () => { closed = true; });
  for (const chunk of c.input) {
    if (closed) break;
    if (chunk === null) await sleep(25);
    else stdin.emit('data', Buffer.from(chunk, 'hex'));
  }
  const gaveUp = closed && answer === null;
  if (!closed) rl.close();
  return { ...c, out, answer, gaveUp };
}

/** Questions aimed at one thing each: a chunk is text, or bytes where they are not text; null is a pause. */
const WRITTEN = /** @type {Array<Array<string|Buffer|null>>} */ ([
  ['2\r'], ['\r'], ['\n'], [' 2 \r'], ['q\r'], ['x2y', '\x1b[D', '\x1b[3~', '\x01', '\x04', '\r'], ['2\x03'], ['\x03'], ['\x04'],
  ['ab\x04\r'], ['ab\x02\x04\r'], ['abc\x01\x0b\x19\x19\r'], ['one two\x17\x17\r'], ['one two', '\x1bb', '\x1bb', '\x1bd', '\r'],
  ['a.b c', '\x1b[1;5D', '\x1b[1;5D', '\x1b[1;5C', '\x1b\x7f', '\r'], ['abc', '\x1f', '\x1f', '\x1e', '\r'],
  ['x. . y', '\x01', '\x06', '\x1bd', '\r'], ['x. . y', '\x01', '\x06', '\x1bf', '\x1bf', '\x1b[3;5~', '\r'],
  ['a.. ,b  c', '\x1bb', '\x1bb', '\x1bb', '\x1bb', '\x17', '\r'], ['a ,.b', '\x17', '\x17', '\r'],
  ['one\x15two\x15\x19\x1by\x1by\r'], ['abc\x01\x0b', 'x', '\x19', '\x1by', '\r'], ['ab', '\x1b', null, 'b', '\r'], ['ab', '\x1b', 'b', '\r'],
  ['ab\x1b', null, '\x1b[D', 'c\r'], ['\x1b\x1b[D'], ['\x1b[[A\x1b[99x\x1b[15~\x1b[200~x\x1b[201~\r'], ['a\tb\r'], ['\x1c\x1d\x07\r'],
  ['中文字\r'], ['😀x', '\x1b[D', '\x1b[D', '\x1b[3~', '\r'], ['é\r'], ['\x0c2\r'], ['abc\x1b[H\x1b[F\x1bOH\x1b[4~\x1b[7~\x1b[8~\r'],
  ['abc\x1b[3;5~\x01\x1b[3;5~\r'], ['abc\x01\x1b[3;6~\r'], ['abc\x1b[1;0D\x1b[1;3D\x1bOd\x1b[3^\r'], ['ab\x1b[Z\x1bOC\r'],
  ['abcdefghijklmnopqrstuvwxyz0123456789', '\x01', '\x05', '\x1b[D', '\x7f', '\r'], ['x'.repeat(60), '\x15', '\r'],
  [Buffer.from([0xe4, 0xb8]), Buffer.from([0xad, 0x0d])], [Buffer.from([0xff, 0x32, 0x0d])], ['2', '\r\n'], ['2\r3\r'],
]).map((input) => input.map((k) => (k === null ? null : typeof k === 'string' ? hex(k) : k.toString('hex'))));

/** A number from 0 to 1 that follows from the seed, mulberry32. @param {number} seed */
function random(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const TEXT = ['a', 'b', 'x', 'Z', '0', '1', '2', '_', '.', '-', '/', ' ', ' ', '\t', '中', 'é', '😀', '́', '\x1c'];
const EDITS = ['\x7f', '\b', '\x01', '\x02', '\x05', '\x06', '\x0b', '\x0c', '\x0e', '\x10', '\x15', '\x17', '\x19', '\x1f', '\x1e', '\x07', '\x00'];
const SEQUENCES = ['\x1b[A', '\x1b[B', '\x1b[C', '\x1b[D', '\x1bOC', '\x1bOD', '\x1b[H', '\x1b[F', '\x1b[1~', '\x1b[4~', '\x1b[7~',
  '\x1b[8~', '\x1b[3~', '\x1b[3;5~', '\x1b[3;6~', '\x1b[3;3~', '\x1b[1;5C', '\x1b[1;5D', '\x1b[1;3D', '\x1bOc', '\x1bOd', '\x1b[3^',
  '\x1b[Z', '\x1b[2~', '\x1b[15~', '\x1bb', '\x1bf', '\x1bd', '\x1bB', '\x1by', '\x1b\x7f', '\x1b\b', '\x1b.', '\x1b\x1b[D', '\x1b\x1b',
  '\x1b[[A', '\x1b[99x', '\x1b[1;0D', '\x1bO5C', '\x1b'];

/** @param {() => number} r @param {any[]} xs */
const pick = (r, xs) => xs[Math.floor(r() * xs.length)];

/** A question with keys at random, in chunks cut anywhere, a character or a sequence in two included. @param {() => number} r */
function made(r) {
  let keys = '';
  const n = 1 + Math.floor(r() * 24);
  for (let i = 0; i < n; i++) {
    const x = r();
    keys += x < 0.5 ? pick(r, TEXT) : x < 0.75 ? pick(r, EDITS) : x < 0.98 ? pick(r, SEQUENCES) : pick(r, ['\x03', '\x04']);
  }
  if (r() < 0.8) keys += pick(r, ['\r', '\n']);
  const bytes = Buffer.from(keys, 'utf8');
  /** @type {Array<string|null>} */
  const input = [];
  let from = 0;
  for (let i = 1; i <= bytes.length; i++) {
    if (i < bytes.length && r() > 0.3) continue;
    const chunk = bytes.subarray(from, i);
    input.push(chunk.toString('hex'));
    from = i;
    if ((chunk[chunk.length - 1] === 0x1b && r() < 0.5) || r() < 0.05) input.push(null);
  }
  return input;
}

async function main() {
  const count = Number(process.env.QUESTION_COUNT || 1500);
  const r = random(Number(process.env.QUESTION_SEED || 1));
  const lines = [];
  for (const input of WRITTEN) {
    for (const columns of [0, 24, 80]) lines.push(await ask({ prompt: PROMPT, columns, dumb: false, input }));
  }
  lines.push(await ask({ prompt: PROMPT, columns: 80, dumb: true, input: WRITTEN[0] }));
  for (let i = 0; i < count; i++) {
    const columns = pick(r, [0, 10, 23, 24, 25, 30, 80]);
    lines.push(await ask({ prompt: r() < 0.8 ? PROMPT : '> ', columns, dumb: r() < 0.05, input: made(r) }));
  }
  const out = process.env.QUESTION_OUT || path.join(__dirname, 'question.golden');
  fs.writeFileSync(out, lines.map((l) => JSON.stringify(l)).join('\n') + '\n');
}

main();
