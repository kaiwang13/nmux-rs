'use strict';
// Writes ../../src/icu.rs and time.golden by running Node's own Intl and `src/base/time.js`, which are the reference: run
// `node tests/data/generate.js` from crates/nmux-time, with ../nmux beside this repository. golden.rs replays time.golden.
//
// src/icu.rs is what Intl knows and the system's time zone database does not say: which names it takes for a time zone, what
// each resolves to, and how a clock in each is labelled (`PST`, `GMT+1`), which is CLDR's choice and not the database's.
// Labels are kept for 2000 to 2040, where a time is something nmux shows now; before that, the earliest of them applies.
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

const NMUX = path.resolve(__dirname, '../../../../../nmux/src');
const time = require(`${NMUX}/base/time.js`);

const ZONEINFO = '/usr/share/zoneinfo';
const FROM = Date.UTC(2000, 0, 1);
const UNTIL = Date.UTC(2040, 0, 1);
const DAY = 86400000;

/** ICU's own names, which no file in the database has. */
const JAVA_IDS = ['ACT', 'AET', 'AGT', 'ART', 'AST', 'BET', 'BST', 'CAT', 'CNT', 'CST', 'CTT', 'EAT', 'ECT', 'IET', 'IST', 'JST', 'MIT',
  'NET', 'NST', 'PLT', 'PNT', 'PRT', 'PST', 'SST', 'VST'];

/** Every name in the database on this machine. */
function filed() {
  const out = [];
  (function walk(dir, rel) {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) walk(path.join(dir, e.name), r);
      else if (fs.readFileSync(path.join(dir, e.name)).subarray(0, 4).toString('latin1') === 'TZif') out.push(r);
    }
  })(ZONEINFO, '');
  return out;
}

const resolved = (name) => { try { return new Intl.DateTimeFormat('en-US', { timeZone: name }).resolvedOptions().timeZone; } catch { return null; } };

// ---- the names Intl takes ----
const candidates = [...new Set([...filed(), ...Intl.supportedValuesOf('timeZone'), ...JAVA_IDS])].filter((n) => !n.startsWith('posix/') && !n.startsWith('right/'));
const names = candidates.filter((n) => resolved(n) !== null).sort((a, b) => (a.toLowerCase() < b.toLowerCase() ? -1 : a.toLowerCase() > b.toLowerCase() ? 1 : 0));
for (let i = 1; i < names.length; i++) if (names[i].toLowerCase() === names[i - 1].toLowerCase()) throw new Error(`two spellings of ${names[i]}`);

// ---- labels ----
const labelFormats = new Map();
const offsetFormats = new Map();
const labelAt = (name, ms) => {
  let f = labelFormats.get(name);
  if (!f) { f = new Intl.DateTimeFormat('en-US', { timeZone: name, timeZoneName: 'short' }); labelFormats.set(name, f); }
  return f.formatToParts(ms).find((p) => p.type === 'timeZoneName').value;
};
/** The offset in seconds east of UTC, as ICU has it. */
const offsetAt = (name, ms) => {
  let f = offsetFormats.get(name);
  if (!f) { f = new Intl.DateTimeFormat('en-US', { timeZone: name, timeZoneName: 'longOffset' }); offsetFormats.set(name, f); }
  const v = f.formatToParts(ms).find((p) => p.type === 'timeZoneName').value;
  if (v === 'GMT') return 0;
  const m = /^GMT([+-])(\d\d):(\d\d)(?::(\d\d))?$/.exec(v);
  if (!m) throw new Error(`offset ${v}`);
  return (m[1] === '-' ? -1 : 1) * (Number(m[2]) * 3600 + Number(m[3]) * 60 + Number(m[4] || 0));
};
/** What ICU writes for an offset with no name: `GMT`, `GMT+1`, `GMT+5:30`, `GMT-0:44:30`. Mirrored by `gmt` in lib.rs. */
const gmt = (s) => {
  if (s === 0) return 'GMT';
  const a = Math.abs(s);
  const [h, m, sec] = [Math.floor(a / 3600), Math.floor(a / 60) % 60, a % 60];
  return `GMT${s < 0 ? '-' : '+'}${h}${m || sec ? `:${String(m).padStart(2, '0')}` : ''}${sec ? `:${String(sec).padStart(2, '0')}` : ''}`;
};

/** The first moment in (lo, hi] at which `name` has `offset` labelled `label`, which it does at hi. */
function firstAt(name, lo, hi, offset, label) {
  while (hi - lo > 1) {
    const mid = Math.floor((lo + hi) / 2);
    if (offsetAt(name, mid) === offset && labelAt(name, mid) === label) hi = mid;
    else lo = mid;
  }
  return hi;
}

/** For one name, from when each offset is labelled otherwise than `gmt` says. */
function labelRuns(name) {
  const runs = [];
  const current = new Map();
  let prev = null;
  for (let t = FROM; t < UNTIL; t += DAY / 2) {
    const offset = offsetAt(name, t);
    const label = labelAt(name, t);
    const was = current.has(offset) ? current.get(offset) : gmt(offset);
    if (label !== was) {
      runs.push([prev === null ? null : firstAt(name, prev, t, offset, label), offset, label]);
      current.set(offset, label);
    }
    prev = t;
  }
  return runs;
}

const tables = new Map();
const labelled = [];
for (const name of names) {
  const runs = labelRuns(name);
  if (!runs.length) continue;
  const key = JSON.stringify(runs);
  if (!tables.has(key)) tables.set(key, `L${tables.size}`);
  labelled.push([name, tables.get(key)]);
}
labelled.sort((a, b) => (a[0] < b[0] ? -1 : 1));

const rs = (s) => JSON.stringify(s);
const src = [
  `//! Generated by \`tests/data/generate.js\` from Node ${process.version} (ICU ${process.versions.icu}, tzdata ${process.versions.tz}, CLDR ${process.versions.cldr}): do`,
  '//! not edit. What Intl knows that the time zone database does not say.',
  '#![allow(clippy::unreadable_literal)]',
  '',
  '/// From a moment on, in ms since 1970, how a clock at an offset in seconds is labelled, until a later entry for that offset.',
  'pub(crate) type Runs = &\'static [(i64, i32, &\'static str)];',
  '',
  '/// Every name Intl takes for a time zone, as it spells it, with the name it resolves to, ordered by the name in lowercase.',
  `pub(crate) const NAMES: &[(&str, &str)] = &[`,
  ...names.map((n) => `    (${rs(n)}, ${rs(resolved(n))}),`),
  '];',
  '',
  ...[...tables].map(([key, id]) => {
    const runs = JSON.parse(key).map(([from, offset, label]) => `(${from === null ? 'i64::MIN' : from}, ${offset}, ${rs(label)})`);
    return `const ${id}: Runs = &[${runs.join(', ')}];`;
  }),
  '',
  '/// How a clock is labelled where that is not the GMT offset: for a name, from a moment on, the label of an offset in seconds.',
  'pub(crate) const LABELS: &[(&str, Runs)] = &[',
  ...labelled.map(([n, id]) => `    (${rs(n)}, ${id}),`),
  '];',
  '',
];
fs.writeFileSync(path.join(__dirname, '..', '..', 'src', 'icu.rs'), src.join('\n'));

// ---- golden cases ----
let seed = 0x6e6d7578;
const random = () => {                                                                  // mulberry32, so the cases stay the same
  seed = (seed + 0x6d2b79f5) | 0;
  let t = seed;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const pick = (list) => list[Math.floor(random() * list.length)];

const lines = [];
const format = (zone, ms) => {
  const w = time.wall(ms, zone);
  const d = time.dayOf(ms, zone);
  // The day's key and its weekday are in the stamp and the words, and are checked against them.
  if (d.key !== time.stamp(ms, zone).slice(0, 10).replace(/-0/g, '-') || !d.words.startsWith(`${w.weekday} `)) throw new Error(`${zone} ${ms}`);
  const entry = { k: 'f', zone, ms, offset: offsetAt(zone, ms), stamp: time.stamp(ms, zone), words: d.words, mon: time.monthShort(ms, zone) };
  if (ms >= FROM && ms < UNTIL) entry.label = time.zoneLabel(ms, zone);
  lines.push(JSON.stringify(entry));
};

for (const name of names) {
  format(name, Date.UTC(2026, 0, 15, 12, 34, 56, 789));
  format(name, Date.UTC(2026, 6, 15, 23, 59, 59, 999));
}
for (const name of ['america/new_york', 'EUROPE/PARIS', 'utc', 'pst', 'Asia/calcutta']) format(name, Date.UTC(2026, 6, 15));
for (const offset of ['+05:30', '+0530', '-08', '+00:00', '-00:00', '+23:59', '-12:00']) format(offset, Date.UTC(2026, 6, 15, 1, 2, 3));

/** Zones whose clocks change in ways worth testing: at midnight, by half an hour, twice a year, by a whole day. */
const EDGY = ['America/Los_Angeles', 'America/New_York', 'Europe/London', 'Europe/Paris', 'Europe/Dublin', 'Europe/Lisbon', 'Africa/Cairo',
  'Africa/Casablanca', 'Asia/Beirut', 'Asia/Gaza', 'America/Havana', 'America/Santiago', 'America/Asuncion', 'Australia/Lord_Howe',
  'Australia/Sydney', 'Pacific/Auckland', 'Pacific/Chatham', 'Pacific/Apia', 'Asia/Tehran', 'America/Godthab', 'America/Nuuk',
  'Antarctica/Troll', 'America/Sao_Paulo', 'America/Mexico_City', 'America/Cancun', 'Asia/Kathmandu', 'Europe/Moscow', 'America/St_Johns',
  'Asia/Pyongyang', 'Europe/Kyiv', 'America/Bahia_Banderas', 'America/Indiana/Knox'];
const transitions = (zone, from, until) => {
  const out = [];
  let prev = offsetAt(zone, from);
  for (let t = from + 3600000; t < until; t += 3600000) {
    const o = offsetAt(zone, t);
    if (o !== prev) {
      let lo = t - 3600000;
      let hi = t;
      while (hi - lo > 1) { const mid = Math.floor((lo + hi) / 2); if (offsetAt(zone, mid) === o) hi = mid; else lo = mid; }
      out.push(hi);
      prev = o;
    }
  }
  return out;
};
const edges = new Map();
for (const zone of EDGY) {
  if (!resolved(zone)) continue;
  const at = transitions(zone, Date.UTC(2010, 0, 1), Date.UTC(2031, 0, 1));
  edges.set(zone, at);
  for (const t of at.filter((x) => x >= Date.UTC(2020, 0, 1) || random() < 0.2)) { format(zone, t - 1); format(zone, t); }
}
for (let i = 0; i < 800; i++) format(pick(names), Math.floor(Date.UTC(1970, 0, 1) + random() * (UNTIL - Date.UTC(1970, 0, 1))));

// ---- parseWhen ----
// `offsets`: what the zone is at then, at the time meant and just before it, as where a midnight is skipped, by which golden.rs sees
// that its database has it otherwise.
const parse = (text, now, zone) => {
  const ms = time.parseWhen(text, now, zone);
  lines.push(JSON.stringify({ k: 'p', text, now, zone, ms, offsets: [now, ms, ms - 1].map((t, i) => (i === 0 || ms !== null ? offsetAt(zone, t) : null)) }));
};
const TEXTS = ['today', 'yesterday', 'TODAY', ' yesterday ', '2026-11-01', '2026-11-01 14:00', '2026-11-01T14:00', '2026-11-01t14:00:59', '2026-11-0114:00',
  '2026-11-123:00', '2026-1-2', '14:00', '9:05', '09:05:07', '00:00', '23:59:59', '2h', '90m', '3d', '1.5h', '45s ago', '2 h', '2h  ago',
  '0099-01-01', '2028-02-29', '2027-02-29', '2026-02-30', '2026-13-01', '2026-00-10', '2026-11-01 24:00', '25:99', '12:60', '12:00:60', 'soon',
  '', '2026-11', '14', '-2h', '2026-11-01 14', '1e3s', '٣h', '2026-11-01 01:30', '2026-03-08 02:30', '2026-03-29 02:30', '2026-10-25 01:30',
  '2011-12-30', '2011-12-30 12:00', '2026-04-24', '2026-04-24 00:30'];
const NOWS = [Date.UTC(2026, 10, 2, 20, 30), Date.UTC(2026, 3, 24, 12), Date.UTC(2026, 3, 25, 0, 30), Date.UTC(2011, 11, 31, 10), Date.UTC(2026, 2, 8, 10, 15)];
const PARSE_ZONES = ['UTC', 'America/Los_Angeles', 'Africa/Cairo', 'Pacific/Apia', 'Asia/Kathmandu', 'America/Havana'];
for (const zone of PARSE_ZONES) for (const now of NOWS) for (const text of TEXTS) parse(text, now, zone);
for (const zone of ['Africa/Cairo', 'America/Havana', 'Asia/Beirut', 'America/Santiago', 'Pacific/Apia', 'America/Asuncion']) {
  for (const t of edges.get(zone) || []) {
    for (const back of [0, 3600000, 2 * 3600000, DAY, DAY + 3600000]) {
      parse('today', t + 3600000 - back, zone);
      parse('yesterday', t + 3600000 + DAY - back, zone);
    }
    const local = time.stamp(t, zone);
    parse(local.slice(0, 10), t, zone);
    parse(local.slice(0, 16), t, zone);
  }
}

// ---- the zone of a process: what TZ says, as Intl reads it ----
const ASKED = [null, 'America/New_York', ':America/New_York', '/usr/share/zoneinfo/Europe/Paris', 'Europe/Paris', 'america/new_york', 'US/Eastern',
  'UTC0', 'EST5EDT,M3.2.0,M11.1.0', 'EST5EDT', 'Not/AZone', ':/etc/localtime', '+05:30', 'utc', 'UTC', 'GMT', 'Asia/Calcutta', 'IST', ''];
const TZS = [null, '', 'America/New_York', ':America/New_York', 'US/Eastern', 'america/new_york', 'Asia/Calcutta', 'EST5EDT', 'UTC', 'Etc/UTC', 'utc',
  'UTC0', 'EST5EDT,M3.2.0,M11.1.0', '/usr/share/zoneinfo/Europe/Paris', ':/etc/localtime', 'Not/AZone', 'PST', '+05:30', 'Europe/Kyiv', 'GMT'];
const localtime = fs.readlinkSync('/etc/localtime').replace(/^.*\/zoneinfo\//, '');
for (const tz of TZS) {
  const env = { ...process.env };
  if (tz === null) delete env.TZ; else env.TZ = tz;
  const script = `const { zone } = require(${JSON.stringify(`${NMUX}/base/time.js`)}); process.stdout.write(JSON.stringify(${JSON.stringify(ASKED)}.map((a) => zone(a))));`;
  const zones = JSON.parse(execFileSync(process.execPath, ['-e', script], { env, encoding: 'utf8' }));
  ASKED.forEach((asked, i) => lines.push(JSON.stringify({ k: 'z', tz, localtime, asked, zone: zones[i] })));
}

fs.writeFileSync(path.join(__dirname, 'time.golden'), `${lines.join('\n')}\n`);
process.stdout.write(`${names.length} names, ${labelled.length} labelled with ${tables.size} tables, ${lines.length} cases\n`);
