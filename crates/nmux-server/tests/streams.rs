//! Output of every kind, through the pipeline into the emulator, read in one piece between pauses and in pieces cut
//! anywhere: the emulator ends the same, history and all. The emulator acts on the tokens the pipeline lexed, so this is
//! also what says that a token cut by the end of a read, or held over a pause, reaches it as it would whole.

mod common;

use std::fmt::Write as _;

use common::Fed;
use nmux_io::Time;
use nmux_server::output::Pipeline;

/// The same numbers for the same seed: xorshift.
struct Rng(u64);

impl Rng {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % below as u64).unwrap()
    }
}

const MARKS: &str = "tok";

/// Pieces of output: text of every kind, controls, sequences whole and cut short, and what the pipeline edits.
const PIECES: &[&[u8]] = &[
    b"hello world ",
    b"a line long enough to wrap at eighty columns, and then some more of it, and more again, until it has gone well past",
    "中文字符 😀 e\u{301} ".as_bytes(),
    b"\xff\xe4\xb8 ",
    b"\xc2\x9b31mC1 ",
    b"\r\n",
    b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n",
    b"\n",
    b"\r",
    b"\t",
    b"\x08\x07",
    b"\x1b[1;31m",
    b"\x1b[38;2;1;2;3m",
    b"\x1b[m",
    b"\x1b[5;10H",
    b"\x1b[H",
    b"\x1b[3d",
    b"\x1b[2A\x1b[10C",
    b"\x1b[K",
    b"\x1b[2J",
    b"\x1b[3J",
    b"\x1b[J",
    b"\x1b[2;10r",
    b"\x1b[r",
    b"\x1b[2S\x1b[T",
    b"\x1b[6n",
    b"\x1b[c",
    b"\x1b]0;title\x07",
    b"\x1b]2;other\x1b\\",
    b"\x1b]52;c;aGk=\x07",
    b"\x1b]133;A;nmux=tok\x07",
    b"\x1b]133;D;0;nmux=tok\x07",
    b"\x1b]133;B;nmux=other\x07",
    b"\x1b7",
    b"\x1b8",
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?47h",
    b"\x1b[?47l",
    b"\x1b[?25l\x1b[4h\x1b[?2004h",
    b"\x1b(0lqk\x1b(B",
    b"\x1bP1$r\x1b\\",
    b"\x1bOA",
    b"\x1b\x1b",
    b"\x1b[1",
    b"\x1b]0;unfinished",
    b"\x1b[H\x1b[2K\x1b[1B\x1b[2K\x1b[1B\x1b[2K\x1b[H",
];

/// A program's output as stretches between pauses.
fn stretches(rng: &mut Rng) -> Vec<Vec<u8>> {
    (0..12).map(|_| (0..=rng.next(30)).flat_map(|_| PIECES[rng.next(PIECES.len())].iter().copied()).collect()).collect()
}

/// Everything the emulator ends with: the history and the screens as captured, with colours, where the cursors are and
/// were saved, the modes, how far it has parsed, and what went to the history.
fn state(f: &mut Fed) -> String {
    let e = &f.emulator;
    let t = e.term();
    let a = t.active();
    let mut out = format!(
        "{}\ncursor {} {} alt {} saved {:?} {:?} parsed {} trimmed {} modes {:?}\n",
        e.capture(None, true),
        a.cursor_x(),
        a.cursor_y(),
        e.on_alternate(),
        e.saved_normal(),
        e.saved_alternate(),
        e.processed_offset(),
        e.trimmed(),
        t.modes(),
    );
    if f.keeper.is_some() {
        let _ = writeln!(out, "{:?}", f.kept());
    }
    out
}

/// The stretches through a pipeline and emulator, each read as `cut` says, with a pause after each.
fn run(make: impl Fn() -> Fed, stretches: &[Vec<u8>], cut: &mut dyn FnMut(usize) -> usize) -> String {
    let mut f = make();
    for (i, s) in stretches.iter().enumerate() {
        let mut at = 0;
        while at < s.len() {
            let end = (at + cut(s.len() - at)).min(s.len());
            f.feed_bytes(&s[at..end]);
            at = end;
        }
        if i % 3 == 2 {
            f.resize(70 + u32::try_from(i).unwrap(), 20 + u32::try_from(i).unwrap() % 7);
        }
        if let Some(c) = f.pipeline.flush(&mut f.tracker, Time::ZERO) {
            f.give(&c);
        }
    }
    state(&mut f)
}

#[test]
fn the_emulator_ends_the_same_however_the_output_was_read() {
    type Make = (&'static str, fn() -> Fed);
    let makes: [Make; 4] = [
        ("tracking", || marked(Fed::tracking(80, 24, 100, false), false)),
        ("tracking, kept", || marked(Fed::tracking(80, 24, 100, true), false)),
        ("fixed", || marked(Fed::fixed(24, 300, false), true)),
        ("fixed, kept", || marked(Fed::fixed(24, 300, true), true)),
    ];
    let mut dump = String::new();
    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let output = stretches(&mut rng);
        for (name, make) in makes {
            let whole = run(make, &output, &mut |left| left);
            let cut = run(make, &output, &mut |left| 1 + rng.next(left.min(40)));
            assert_eq!(cut, whole, "seed {seed}, {name}");
            let _ = write!(dump, "== seed {seed}, {name}\n{whole}");
        }
    }
    // to compare the emulator with another build of it
    if let Ok(path) = std::env::var("STREAMS_OUT") {
        std::fs::write(path, dump).unwrap();
    }
}

/// A fed emulator that knows the marks of its shell.
fn marked(mut f: Fed, detect_resets: bool) -> Fed {
    let keep = f.keeper.is_some();
    f.pipeline = Pipeline::new(detect_resets, 0, Some(MARKS.to_owned()), keep);
    f
}
