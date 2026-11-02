'use strict';
// Writes patterns.golden by asking V8 what `new RegExp(source, flags)` makes of patterns, as `nmux search` and `nmux wait`
// compile them (`src/cli/main.js` in ../nmux), and what they find in a set of texts: run `node tests/data/patterns.js` from
// crates/nmux-history. patterns.rs replays it. PATTERNS_COUNT, PATTERNS_SEED and PATTERNS_OUT make another, larger set, to
// look for differences beyond these.
//
// The first line is the texts. Each line after it is a pattern with its flags: `i` as `search -i` has it, `m` as
// `wait --text` has it, or none. It has either the error V8 gives, or the texts the pattern matches, as `re.test` says, each
// with its matches between `<` and `>` as `matchText` marks them, with `text.replace` and a global copy. A marking that would
// cut a character in two, which only an empty match inside a surrogate pair makes, is null.
const fs = require('node:fs');
const path = require('node:path');

const TEXTS = [
  '', 'a', 'aa', 'ab', 'abc', 'aaa', 'abab', 'ABC', 'aBc', 'b', 'xyz', 'foo bar', 'foobar', 'a-b_c', '123', 'a1b2', ' \t',
  'a\nb', 'a\rb', 'a\r\nb', 'line1\nline2\n', 'é', 'Éé', 'ß', 'ſ', 'K', 'k', 's', 'S', 'K', 'Σσς', 'İi', '😀', 'a😀b',
  ' x', 'x y', '﻿', '{}[]()', 'a{2}', 'a{', '$5', 'a.b', 'a/b', '\\', '\x01', '\x00z', '\x08', 'Needle-one',
  'tic-tac-toe', '0x41', 'qq', '-]', 'A-Z', 'b\nb',
];

/** Patterns aimed at what JavaScript, without the `u` flag, makes of its own syntax. */
const WRITTEN = [
  // classes of characters, and what JavaScript says they are
  '\\d', '\\D', '\\w', '\\W', '\\s', '\\S', '^\\d+$', '^\\w$', '^\\s$', '\\bb', 'b\\b', '\\Bb', 'a\\Bb', '.', 'a.b', '^.$', '[^]',
  '[]', '[^]+', 'x[]', '[\\d-]+', '[\\W]', '[\\s\\S]', '[a-z]', '[A-Z]+', '[^a-z]', '[a-]', '[-a]', '[a\\-z]', '[\\d-z]',
  '[a-\\d]', '[\\w-.]', '[z-a]', '[\\b]', '[\\B]', '[.]', '[\\]]', '[]]', '[[]', '[^-]', '[--]', '[&&]', '[~~]', '[a-z&&b]',
  '[\\-]', '[\\\\]', '[\\1]', '[\\0]', '[\\07]', '[\\cA]', '[\\c1]', '[\\c_]', '[\\c*]', '[\\x41]', '[\\u00e9]', '[é]',
  '[😀]', '[\\k]', '[\\k<n>]', '(?<n>a)[\\k<n>]',
  // escapes
  '\\x41', '\\x4', '\\xZZ', '\\u00e9', '\\u00', '\\uZZZZ', '\\u{41}', '\\ud83d\\ude00', '\\ud83d', '\\t', '\\n', '\\r', '\\f',
  '\\v', '\\0', '\\00', '\\012', '\\0z', '\\1', '\\2', '\\8', '\\9', '\\10', '\\18', '\\377', '\\400', '\\cA', '\\ca',
  '\\c1', '\\c', '\\c_', '\\/', '\\-', '\\.', '\\$', '\\^', '\\a', '\\e', '\\g', '\\h', '\\i', '\\j', '\\k', '\\l', '\\m',
  '\\o', '\\p', '\\p{L}', '\\P{L}', '\\q', '\\y', '\\z', '\\A', '\\Z', '\\E', '\\G', '\\K', '\\Q', '\\R', '\\X', '\\_', '\\ ',
  '\\é', '\\😀', 'a\\',
  // groups and references
  '(a)\\1', '^(a)\\1$', '(a)\\2', '(a)(b)\\2', '\\1(a)', '(a)?\\1b', '(a)|\\1b', '(?<x>q)\\k<x>', '(?<x>q)\\k<y>', '\\k<x>',
  '(?<x>q)\\k', '(?<x>q)\\kx', '(?<x>a)(?<x>b)', '(?<x>a)|(?<x>b)', '(?<1>a)', '(?<a1>a)\\k<a1>', '(?<é>a)', '(?<$>a)',
  '(?<_>a)', '(?<>a)', '(?<a', '(?:a)', '(?:)', '()', '(', ')', '(a', 'a)', '(?', '(?a)', '(?i)a', '(?#c)', '(?=a)', '(?!a)',
  '(?<=a)b', '(?<!a)b', '(?<=a+)b', '(?<=a|bc)d', '(?<=(a))b\\1', 'foo(?=bar)', 'foo(?!bar)', '(?<=\\$)\\d', '(?<!\\$)\\d',
  '((a)|b)+', '(a)|b', '(a*)*b', '(a|ab)(c|bcd)', '(?:a|b)*?c', 'a(?=b)*', 'a(?!b)+', '(?<=a)*', '(?<!a)?b',
  // quantifiers, and what is not one
  'a*', 'a+', 'a?', 'a*?', 'a+?', 'a??', 'a{2}', 'a{2,}', 'a{1,2}', 'a{2,1}', 'a{,2}', 'a{', 'a{1', 'a{1,', 'a{a}', '{', '}',
  '{2}', 'a{2}{3}', 'a**', 'a*+', 'a+*', 'a???', '*', '+', '?', '*a', 'a|*', '^*', '$+', '\\b*', '\\B+', 'a{0}', 'a{0,0}b',
  'x{2}', '^x{2}$', 'a{99999999999}', 'a{1}?', '}]', ']', 'a]', 'a}',
  // alternation and anchors
  '|', 'a|', '|a', 'a||b', '^', '$', '^$', '^a', 'a$', '^b$', '^a|b$', 'a^', '$a', '^^', '$$', '\\$$',
  // case and letters JavaScript folds its own way
  'k', 'K', 's', 'S', 'ſ', 'K', 'ß', 'SS', 'é', 'É', 'σ', 'Σ', 'ς', 'i', 'I', 'İ', 'ı', '[a-z]+', '[K]', '[k-k]', '\\u212a',
  // text that is only text
  'needle-\\w+$', 'tic', 'tac-toe', '😀', 'a😀', '😀+', '^.+$', '^..$', 'Needle', 'foo bar', '\\/', 'a/b', 'a\\/b', '"', "'", '`',
  '#', '%', '&', '~', '@', '=', '!', ',', ';', ':', '<', '>', ' ', '  ', '\t',
  // flags set and cleared for a group
  '(?i:a)', '(?-i:a)b', '(?i:k)', '(?m:^b)', '(?m:a$)', '(?s:a.b)', '(?ims-:x)', '(?i-m:^a)', '(?-m:^b)', '(?i-i:a)', '(?ii:a)',
  '(?--i:a)', '(?-:a)', '(?-)', '(?i)', '(?I:a)', '(?i=a)',
  // an error shown with what it is about
  'a/(', 'a\n(', '(?<x>a)(?<x>b)', '(?<x>a)(?:|(?<x>b))', '(?<x>(?<x>a)|b)',
  // where this is known to differ
  '(?:(a)|b)+\\1', '(?<=\\1(a))b', '(?<=(-|\\b))a', '(?<=(\\b-)+)a', '(|b)+', 'a{1001}', '^a{0,1001}$',
];

let seed = Number(process.env.PATTERNS_SEED || 0x2545f491);
/** mulberry32: the same patterns every time. */
function rand() {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
const pick = (/** @type {string[]} */ xs) => xs[Math.floor(rand() * xs.length)];

const ATOMS = ['a', 'b', 'c', 'A', 'B', 'k', 's', 'é', '1', '2', ' ', '-', '_', '.', '\\d', '\\D', '\\w', '\\W', '\\s', '\\S',
  '\\b', '\\B', '\\x41', '\\u00e9', '\\t', '\\n', '\\0', '\\1', '\\2', '\\8', '\\12', '\\k<n>', '\\k', '\\cA', '\\c1', '\\/',
  '\\-', '\\.', '\\$', '^', '$', '{', '}', ']', '\\', ')', '(', '|', '*', '+', '?', '😀', 'ſ', 'K'];
const CLASS_ATOMS = ['a', 'b', 'z', 'A', 'K', '-', '^', ']', '[', '\\d', '\\w', '\\s', '\\D', '\\b', '\\-', '\\]', '\\\\', '\\1',
  '\\0', '\\cA', '\\c1', '\\c_', '\\k', 'é', '0', '9', '.', '&&', '--', '~~'];
const QUANTS = ['*', '+', '?', '*?', '+?', '??', '{2}', '{1,}', '{1,2}', '{2,1}', '{,2}', '{0}', '{1,2}?', '{'];
const GROUPS = ['(', '(', '(?:', '(?=', '(?!', '(?<=', '(?<!', '(?<n>', '(?<m>', '(?'];

function cls() {
  let s = rand() < 0.2 ? '[^' : '[';
  const n = Math.floor(rand() * 4);
  for (let i = 0; i < n; i++) {
    s += pick(CLASS_ATOMS);
    if (rand() < 0.25) s += `-${pick(CLASS_ATOMS)}`;
  }
  return rand() < 0.95 ? `${s}]` : s;
}

/** @param {number} depth */
function seq(depth) {
  let s = '';
  const n = 1 + Math.floor(rand() * 4);
  for (let i = 0; i < n; i++) {
    const r = rand();
    if (r < 0.15 && depth < 2) s += pick(GROUPS) + seq(depth + 1) + (rand() < 0.93 ? ')' : '');
    else if (r < 0.3) s += cls();
    else s += pick(ATOMS);
    if (rand() < 0.3) s += pick(QUANTS);
    if (rand() < 0.1) s += '|';
  }
  return s;
}

/** @param {string} source @param {string} flags */
function verdict(source, flags) {
  let re;
  try { re = new RegExp(source, flags); } catch (e) { return { p: source, f: flags, e: /** @type {Error} */ (e).message }; }
  const all = new RegExp(source, `${flags}g`);
  /** @type {[number, string|null][]} */
  const t = [];
  TEXTS.forEach((text, i) => {
    if (!re.test(text)) return;
    const marked = text.replace(all, (m) => `<${m}>`);
    t.push([i, marked.isWellFormed() ? marked : null]);
  });
  return { p: source, f: flags, t };
}

const lines = [JSON.stringify({ texts: TEXTS })];
const seen = new Set();
const add = (/** @type {string} */ source, /** @type {string} */ flags) => {
  const key = `${flags}/${source}`;
  if (seen.has(key)) return;
  seen.add(key);
  lines.push(JSON.stringify(verdict(source, flags)));
};
for (const source of WRITTEN) for (const flags of ['', 'i', 'm']) add(source, flags);
const count = Number(process.env.PATTERNS_COUNT || 1200);
for (let i = 0; i < count; i++) add(seq(0), ['', 'i', 'm'][i % 3]);
fs.writeFileSync(process.env.PATTERNS_OUT || path.join(__dirname, 'patterns.golden'), `${lines.join('\n')}\n`);
console.log(`${lines.length - 1} patterns, ${lines.filter((l) => l.includes('"e":')).length} of them refused`);
