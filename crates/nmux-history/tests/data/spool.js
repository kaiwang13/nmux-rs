'use strict';
// Writes spool.golden by running the Node spool, which is the reference: `node tests/data/spool.js` from crates/nmux-history,
// with ../nmux beside this repository. src/write/differential.rs replays the same steps on the Rust spool, and requires the
// same answers and the same files, byte for byte.
//
// Each line is one sequence: its steps, each with what Node made of it, and what Node logged. The clock only moves when
// nothing is queued, and the disk is only made to fall behind then, so that what is written does not depend on when.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const NMUX = path.resolve(__dirname, '../../../../../nmux/src');
const { Spool } = require(`${NMUX}/server/output/spool.js`);

const T = 1793600000000;
const rows = (from, n, word = 'row') => Array.from({ length: n }, (_, i) => `${word} ${from + i}`);
const flat = (n) => new Array(n).fill(false);
const append = (r, offset, times = null, wrapped = flat(r.length)) => ({ op: 'append', rows: r, wrapped, offset, times });

/** What is in the directory: every file, its mode, and what it holds, as text when it is UTF-8. */
function files(dir) {
  return fs.readdirSync(dir).sort().map((name) => {
    const file = path.join(dir, name);
    const bytes = fs.readFileSync(file);
    const mode = fs.statSync(file).mode & 0o777;
    const text = bytes.toString('utf8');
    return Buffer.from(text, 'utf8').equals(bytes) ? { name, mode, text } : { name, mode, hex: bytes.toString('hex') };
  });
}

async function run(name, steps) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'spool-golden-'));
  const logs = [];
  const log = { warn: (code, fields) => logs.push([code, { ...fields, ...(fields.file ? { file: path.basename(fields.file) } : {}) }]), info() {} };
  let now = 0;
  let s = null;
  let quiet = true;                                                                       // nothing is queued
  try {
    for (const step of steps) {
      switch (step.op) {
        case 'now': assert.ok(quiet, `${name}: the clock moves only when nothing is queued`); now = step.at; break;
        case 'open':
          assert.equal(s, null);
          s = new Spool({ dir, maxBytes: step.maxBytes, keep: !!step.keep, log, wallNow: () => now, meta: step.meta || null });
          step.result = { lines: s.lines, failed: s.failed };
          break;
        case 'stream': s.stream(step.gen); break;
        case 'newStream': s.newStream(step.gen); break;
        case 'resume': s.resume(step.gen); break;
        case 'alreadyHas': step.result = s.alreadyHas(step.offset); break;
        case 'append': step.result = s.append(step.rows, step.wrapped, step.offset, step.times); quiet = quiet && s.queued === Infinity; break;
        case 'idle': await s.idle(); quiet = true; break;
        case 'behind': assert.ok(quiet, `${name}: the disk falls behind only when nothing is queued`); s.queued = step.on ? Infinity : 0; break;
        case 'describe': s.describe(step.meta); break;
        case 'range': step.result = await s.range(step.from, step.to, { ansi: !!step.ansi }); quiet = true; break;
        case 'lastLines': step.result = await s.lastLines(step.count, { ansi: !!step.ansi }); quiet = true; break;
        case 'lines': step.result = s.lines; break;
        case 'close': await s.close(); s = null; quiet = true; break;
        case 'put': fs.writeFileSync(path.join(dir, step.file), step.text); fs.chmodSync(path.join(dir, step.file), 0o644); break;
        case 'tear': {                                                                    // part of the last chunk, as a server leaves it that went in the middle of a write
          const file = path.join(dir, step.file);
          const text = fs.readFileSync(file, 'latin1');
          const marks = [...text.matchAll(/^=.*$/gm)];
          const last = marks[marks.length - 2];
          step.size = /** @type {number} */ (last.index) + last[0].length + 1 + step.bytes;
          fs.truncateSync(file, step.size);
          break;
        }
        case 'files': step.result = files(dir); break;
        default: throw new Error(`${name}: ${step.op}?`);
      }
    }
    assert.equal(s, null, `${name}: ends closed`);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return { name, steps, logs };
}

const named = (steps, op) => steps.filter((st) => st.op === op);
/** The names in the last snapshot of a sequence. */
const lastNames = (seq) => named(seq.steps, 'files').at(-1).result.map((f) => f.name);

async function main() {
  const out = [];

  out.push(await run('streams, times and colours, kept whole', [
    { op: 'now', at: T },
    { op: 'open', keep: true, maxBytes: 0, meta: { id: 's1', name: 'work "one" \\ \n\t\u0001\u001f\u007f ✓ 中  ', createdAt: '2026-11-02T10:00:00.000Z', cwd: '/home/x', argv: ['bash', '-l'] } },
    { op: 'files' },
    { op: 'stream', gen: 1 },
    append(rows(0, 5), 5, [0, T, T + 999, T + 1500, 0]),
    append(rows(5, 1), 6, [T]),
    append(['\x1b[0;31mred\x1b[0m', 'wrapped on', 'and on'], 40, null, [false, true, true]),
    { op: 'idle' },
    { op: 'now', at: T + 5000 },
    append(['a', 'b'], 50, [0, 0]),
    { op: 'newStream', gen: 2 },
    append(['x\x1b[3Cy', '中文 ✓', '', '   '], 10, [T + 3000, T + 3000, T + 2001, T + 1000]),
    append([], 11),
    append(['late'], 12, [T - 86400000]),
    { op: 'idle' },
    { op: 'range', from: 0, to: 6 },
    { op: 'range', from: 6, to: 9, ansi: true },
    { op: 'range', from: 6, to: 9 },
    { op: 'range', from: 3, to: 3 },
    { op: 'range', from: 100, to: 200 },
    { op: 'lastLines', count: 2 },
    { op: 'lastLines', count: null, ansi: true },
    { op: 'describe', meta: { id: 's1', name: 'renamed', cwd: '/home/x', argv: ['bash'] } },
    { op: 'lines' },
    { op: 'close' },
    { op: 'files' },
  ]));

  const rolling = await run('rolling over, bounded, with rows lost', [
    { op: 'now', at: T },
    { op: 'open', maxBytes: 600 },
    { op: 'stream', gen: 3 },
    ...Array.from({ length: 6 }, (_, i) => append(rows(i * 10, 10), (i + 1) * 100)),
    { op: 'idle' },
    { op: 'files' },
    { op: 'behind', on: true },
    append(rows(60, 5), 650),
    append(rows(65, 3), 680),
    { op: 'behind', on: false },
    append(rows(68, 20), 900, Array.from({ length: 20 }, (_, i) => T + 400 * i)),
    { op: 'idle' },
    { op: 'files' },
    append(rows(88, 40, 'a longer row than the others'), 1300),
    append(rows(128, 2), 1320),
    { op: 'idle' },
    { op: 'files' },
    { op: 'range', from: 0, to: 5 },
    { op: 'range', from: 128, to: 130 },
    { op: 'range', from: 120, to: 130, ansi: true },
    { op: 'lastLines', count: 3 },
    { op: 'lines' },
    { op: 'close' },
    { op: 'files' },
  ]);
  const named60 = named(rolling.steps, 'files')[1].result.map((f) => f.name);
  assert.ok(named60.includes('spool-60'), `a file starts with the lost rows: ${named60}`);
  out.push(rolling);

  out.push(await run('a server that went in the middle of a write', [
    { op: 'now', at: T },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'stream', gen: 1 },
    append(rows(0, 10), 100, Array.from({ length: 10 }, (_, i) => T + 250 * i)),
    append(rows(10, 4), 200),
    { op: 'close' },
    { op: 'tear', file: 'spool-0', bytes: 20 },
    { op: 'files' },
    { op: 'now', at: T + 60000 },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'files' },
    { op: 'stream', gen: 1 },
    { op: 'resume', gen: 1 },
    { op: 'alreadyHas', offset: 100 },
    { op: 'alreadyHas', offset: 101 },
    append(rows(10, 3), 130),
    { op: 'idle' },
    { op: 'lastLines', count: null },
    { op: 'close' },
    { op: 'files' },
  ]));

  out.push(await run('torn in the middle of a character', [
    { op: 'now', at: T },
    { op: 'open', keep: true, maxBytes: 0 },
    append(['中'.repeat(10)], 30, [T]),
    append(['中'.repeat(10), 'x'], 63, [T, T]),
    { op: 'close' },
    { op: 'tear', file: 'spool-0', bytes: 5 },
    { op: 'files' },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'files' },
    append(['文'], 66, [T + 1]),
    { op: 'close' },
    { op: 'files' },
  ]));

  out.push(await run('a file started for a chunk that never got as far as its mark', [
    { op: 'put', file: 'spool-0', text: '@1\n.row 0\n.row 1\n=3:100:2\n' },
    { op: 'put', file: 'spool-2', text: '@2\n.row 2\n.ro' },
    { op: 'now', at: T },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'files' },
    { op: 'resume', gen: 3 },
    { op: 'alreadyHas', offset: 100 },
    { op: 'stream', gen: 3 },
    append(rows(2, 2), 120, [T, T]),
    { op: 'idle' },
    { op: 'files' },
    { op: 'close' },
    { op: 'put', file: 'spool-4', text: '' },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'files' },
    { op: 'close' },
  ]));

  out.push(await run('a file with no mark at all', [
    { op: 'put', file: 'spool-5', text: '@1\n.row 5\n!2\n+row 8\n.row 9\n.row' },
    { op: 'now', at: T },
    { op: 'open', keep: true, maxBytes: 0 },
    { op: 'files' },
    append(['row 10'], 1),
    { op: 'idle' },
    { op: 'range', from: 9, to: 11 },
    { op: 'range', from: 5, to: 11 },
    { op: 'range', from: 4, to: 11 },
    { op: 'close' },
    { op: 'files' },
  ]));

  const carried = await run('a bounded history carried on by the next server', [
    { op: 'now', at: T },
    { op: 'open', maxBytes: 1000, meta: { id: 'b', name: 'b', createdAt: '2026-11-02T10:00:00.000Z', cwd: '/', argv: [] } },
    { op: 'stream', gen: 7 },
    ...Array.from({ length: 8 }, (_, i) => append(rows(i * 5, 5), (i + 1) * 50, Array.from({ length: 5 }, (_, j) => T + 1500 * i + 300 * j))),
    { op: 'idle' },
    { op: 'close' },
    { op: 'files' },
    { op: 'now', at: T + 100000 },
    { op: 'open', maxBytes: 1000 },
    { op: 'resume', gen: 7 },
    { op: 'alreadyHas', offset: 400 },
    { op: 'alreadyHas', offset: 401 },
    { op: 'resume', gen: 8 },
    { op: 'alreadyHas', offset: 400 },
    { op: 'newStream', gen: 8 },
    { op: 'alreadyHas', offset: 0 },
    ...Array.from({ length: 12 }, (_, i) => append(rows(40 + i * 5, 5), (i + 1) * 10)),
    { op: 'idle' },
    { op: 'files' },
    { op: 'lastLines', count: 4, ansi: true },
    { op: 'close' },
    { op: 'files' },
  ]);
  assert.deepEqual(lastNames(carried), ['meta.json', 'spool-35', 'spool-80'], 'rolled over under the second server');
  out.push(carried);

  fs.writeFileSync(path.join(__dirname, 'spool.golden'), `${out.map((o) => JSON.stringify(o)).join('\n')}\n`);
}

main().catch((e) => { console.error(e); process.exit(1); });
