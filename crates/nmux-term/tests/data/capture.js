'use strict';
// Captures what real programs print, for generate.js to replay through xterm: `node tests/data/capture.js` from
// crates/nmux-term. Each program runs in a pty of its own under a HOME made empty for it, is given keys and resizes on a
// schedule, and is asked to quit; its output goes to captures/<name>.bin and the offsets of its resizes to
// captures/manifest.json. A program that does not quit in time is sent SIGTERM; nothing else is signalled.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const NMUX = path.resolve(__dirname, '../../../../../nmux');
const pty = require(`${NMUX}/node_modules/node-pty`);

const OUT = path.join(__dirname, 'captures');
const REPO = NMUX;
const E = '\x1b';

/** A file to look at: long lines, wide characters, tabs. */
function sample(dir) {
  const lines = [];
  for (let i = 0; i < 120; i++) {
    lines.push(`${String(i).padStart(3, '0')}\t${'word '.repeat(i % 23)}${i % 7 === 0 ? '中文字符 ' : ''}${i % 11 === 0 ? 'é́ ' : ''}end`);
  }
  const file = path.join(dir, 'sample.txt');
  fs.writeFileSync(file, `${lines.join('\n')}\n`);
  return file;
}

/**
 * The programs. `script` is a list of [ms to wait, keys or {resize: [cols, rows]}].
 * @type {Array<{name: string, cols: number, rows: number, cmd: string, args: (dir: string, file: string) => string[], script: Array<[number, string|{resize: [number, number]}]>}>}
 */
const PROGRAMS = [
  {
    name: 'bash', cols: 80, rows: 24, cmd: '/usr/bin/bash', args: () => ['--norc', '--noprofile', '-i'],
    script: [
      [300, "PS1='\\[\\e[1;32m\\]\\u@box\\[\\e[0m\\]:\\[\\e[34m\\]\\w\\[\\e[0m\\]\\$ '\r"],
      [200, 'ls --color=always -la /usr/bin | head -150\r'],
      [400, `printf '\\e[1;31mred\\e[0m \\e[4munder\\e[0m \\e[38;5;208mo\\e[48;2;0;64;128mrgb\\e[0m 中文 é\\n'\r`],
      [200, `echo ${'long line '.repeat(20)}\r`],
      [200, 'for i in $(seq 1 30); do echo "line $i"; done\r'],
      [300, `echo ${'typed but not run '.repeat(6)}`],
      [200, { resize: [50, 20] }],
      [300, { resize: [100, 30] }],
      [300, '\x15clear\r'],
      [300, 'seq 1 12\r'],
      [200, 'exit\r'],
    ],
  },
  {
    name: 'git-log', cols: 100, rows: 30, cmd: '/usr/bin/bash', args: () => ['--norc', '--noprofile', '-i'],
    script: [
      [300, `git -C ${REPO} log --color=always --graph --stat -n 20 --format='%C(yellow)%h%Creset %C(green)%ad%Creset %s' --date=short | cat\r`],
      [800, { resize: [70, 30] }],
      [300, `git -C ${REPO} log --color=always --oneline -n 30 | cat\r`],
      [500, 'exit\r'],
    ],
  },
  {
    name: 'less', cols: 80, rows: 24, cmd: '/usr/bin/less', args: (_dir, file) => ['-R', file],
    script: [
      [400, ' '], [200, ' '], [200, 'b'], [200, '/中文\r'], [300, 'n'],
      [200, { resize: [60, 20] }], [300, ' '], [200, { resize: [120, 40] }], [300, 'G'], [200, 'g'], [300, 'q'],
    ],
  },
  {
    name: 'vim', cols: 80, rows: 24, cmd: '/usr/bin/vim', args: (_dir, file) => ['-u', 'NONE', '-i', 'NONE', '-n', '-N', file],
    script: [
      [600, ':syntax on\r'], [200, ':set number\r'], [200, '20j'], [200, 'Otyped in vim 中文\x1b'], [200, ':split\r'],
      [300, '\x17j'], [200, '50j'], [200, { resize: [100, 30] }], [400, ':vsplit\r'], [300, { resize: [60, 20] }],
      [400, '\x0c'], [300, ':qa!\r'],
    ],
  },
  {
    name: 'top', cols: 100, rows: 30, cmd: '/usr/bin/top', args: () => ['-d', '0.4'],
    script: [[900, ''], [100, { resize: [80, 24] }], [900, ''], [100, 'q']],
  },
  {
    name: 'htop', cols: 100, rows: 30, cmd: '/usr/bin/htop', args: () => ['-d', '5'],
    script: [[1200, ''], [100, { resize: [120, 35] }], [900, ''], [100, 'q']],
  },
  {
    name: 'man', cols: 80, rows: 24, cmd: '/usr/bin/man', args: () => ['ls'],
    script: [[900, ' '], [200, ' '], [200, { resize: [72, 24] }], [500, ' '], [200, 'q']],
  },
];

async function capture(p, dir, file) {
  const env = {
    HOME: dir, TERM: 'xterm-256color', LANG: 'en_US.UTF-8', LC_ALL: 'en_US.UTF-8', PATH: '/usr/bin:/bin',
    PAGER: 'less', MANPAGER: 'less', LESSHISTFILE: '-', GIT_CONFIG_NOSYSTEM: '1', XDG_CONFIG_HOME: path.join(dir, '.config'),
  };
  const child = pty.spawn(p.cmd, p.args(dir, file), { name: 'xterm-256color', cols: p.cols, rows: p.rows, cwd: dir, env, encoding: null });
  const chunks = [];
  let size = 0;
  const events = [];
  child.onData((d) => { const b = Buffer.isBuffer(d) ? d : Buffer.from(d, 'utf8'); chunks.push(b); size += b.length; });
  const exited = new Promise((resolve) => child.onExit(resolve));
  for (const [wait, what] of p.script) {
    await new Promise((r) => setTimeout(r, wait));
    if (typeof what === 'string') { if (what) child.write(what); } else {
      events.push({ at: size, resize: what.resize });
      child.resize(what.resize[0], what.resize[1]);
    }
  }
  const timer = setTimeout(() => child.kill('SIGTERM'), 3000);
  await exited;
  clearTimeout(timer);
  const bytes = Buffer.concat(chunks);
  fs.writeFileSync(path.join(OUT, `${p.name}.bin`), bytes);
  return { name: `capture-${p.name}`, file: `${p.name}.bin`, cols: p.cols, rows: p.rows, scrollback: 200, events, bytes: bytes.length };
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const manifest = [];
  for (const p of PROGRAMS) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), `nmux-term-capture-${p.name}-`));
    try {
      const file = sample(dir);
      const m = await capture(p, dir, file);
      console.log(`${p.name}: ${m.bytes} bytes, ${m.events.length} resizes`);
      delete m.bytes;
      manifest.push(m);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
  fs.writeFileSync(path.join(OUT, 'manifest.json'), `${JSON.stringify(manifest, null, 1)}\n`);
})();
