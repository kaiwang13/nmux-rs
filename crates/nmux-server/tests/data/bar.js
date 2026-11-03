'use strict';
// Writes bar.golden: what Node's `barLine` (src/server/output/bar.js in ../nmux) draws for a range of sessions, moments, keys and
// widths, one case a line, for tests/bar.rs to require the same bytes of: `node tests/data/bar.js` from crates/nmux-server.
const fs = require('node:fs');
const path = require('node:path');

const { barLine } = require(path.resolve(__dirname, '../../../../../nmux/src/server/output/bar.js'));

const NAMES = ['s', 'api', 'cnv_gene', 'a-session-with-a-very-long-name-indeed'];
const RUNNING = [null, 'nvtop', 'make', 'vim', 'café'];
const CLIENTS = [1, 2, 5];
// a summer and a winter moment, a minute before midnight, and a date with two figures
const MOMENTS = [Date.UTC(2026, 10, 2, 3, 59, 30), Date.UTC(2026, 6, 14, 18, 5, 0), Date.UTC(2026, 11, 31, 23, 59, 59)];
const ZONES = ['UTC', 'America/Los_Angeles', 'Europe/Berlin', 'Asia/Kolkata'];
const KEYS = [
  { leader: 'C-\\', bindings: { d: 'detach', c: 'clients', h: 'history', s: 'bar', '?': 'help' } },
  { leader: 'C-a', bindings: { x: 'detach', '?': 'help' } },
  { leader: 'C-\\', bindings: { d: 'detach' } },
  { leader: null, bindings: {}, direct: { 'C-z': 'detach', 'C-\\': 'detach' } },
  { leader: 'C-b', bindings: { h: 'help' } },
  { leader: 'C-\\', bindings: { '?': 'help' }, direct: { 'C-q': 'detach', 'C-z': 'help' } },
];
// nmux's own name, or a program's that embeds it
const BRANDS = [undefined, 'acme', 'nmux'];
const COLS = [1, 7, 8, 9, 12, 16, 20, 24, 30, 36, 44, 52, 60, 70, 80, 90, 100, 120, 160, 240];

const lines = [];
let i = 0;
for (const name of NAMES) {
  for (const cols of COLS) {
    // every width for every name; the rest go round, so that each comes up against many widths
    const running = RUNNING[i % RUNNING.length];
    const clients = CLIENTS[i % CLIENTS.length];
    const now = MOMENTS[i % MOMENTS.length];
    const timeZone = ZONES[i % ZONES.length];
    const keys = KEYS[i % KEYS.length];
    const truecolor = i % 2 === 0;
    const brand = BRANDS[Math.floor(i / KEYS.length) % BRANDS.length];   // each name with every set of keys
    const info = { brand, name, running, clients, now, timeZone, keys, truecolor };
    lines.push(JSON.stringify({ info, cols, line: barLine(info, cols) }));
    i += 1;
  }
}
fs.writeFileSync(path.join(__dirname, 'bar.golden'), `${lines.join('\n')}\n`);
