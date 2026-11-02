//! A server that panics loses its session's screen, so no stream of bytes and resizes may make the emulator panic: random
//! ones, of every byte, sequences cut anywhere, and sizes down to one cell.

use nmux_term::{LineBuf, Terminal};
use nmux_vt::Lexer;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n as u64)).unwrap_or(0)
    }
}

const PIECES: &[&[u8]] = &[
    b"\x1b[",
    b"\x1b]",
    b"\x1bP",
    b"\x1b_",
    b"\x1b",
    b"\x07",
    b"\x18",
    b"\x9b",
    b"\xc2\x9b",
    b"\xc2\x85",
    b"\xc2\x9d",
    b"\xe4\xb8\xad",
    b"\xcc\x81",
    b"\xf0\x9f\x98\x80",
    b"\r\n",
    b"\x08",
    b"\t",
    b"?1049h",
    b"?1049l",
    b"?6h",
    b"?7l",
    b"4h",
    b"2;5r",
    b"r",
    b"#8",
    b"999",
    b"2147483647",
    b";",
    b":",
    b"m",
    b"H",
    b"J",
    b"K",
    b"L",
    b"M",
    b"P",
    b"@",
    b"S",
    b"T",
    b"X",
    b"b",
    b"I",
    b"Z",
    b"'}",
    b"'~",
    b" @",
    b" A",
    b"\"q",
    b"8;;x",
    b"c",
    b"7",
    b"8",
    b"D",
    b"E",
    b"M",
    b"(0",
    b"text ",
];

#[test]
fn nothing_makes_it_panic() {
    // NMUX_ROBUST=cases:seed runs longer, or otherwise
    let (cases, seed) = std::env::var("NMUX_ROBUST")
        .ok()
        .and_then(|v| v.split_once(':').and_then(|(c, s)| Some((c.parse().ok()?, s.parse().ok()?))))
        .unwrap_or((1500, 0x2545_f491_4f6c_dd1d));
    let mut rng = Rng(seed);
    let mut buf = LineBuf::new();
    for case in 0..cases {
        let mut term = Terminal::new(1 + rng.below(30), 1 + rng.below(12), rng.below(40));
        let mut lexer = Lexer::new(0);
        for _ in 0..rng.below(60) {
            let mut bytes = Vec::new();
            for _ in 0..rng.below(40) {
                if rng.below(3) == 0 {
                    bytes.extend((0..rng.below(8)).map(|_| u8::try_from(rng.below(256)).unwrap_or(0)));
                } else {
                    bytes.extend_from_slice(PIECES[rng.below(PIECES.len())]);
                }
            }
            lexer.feed(&bytes, |t| term.advance(&t));
            match rng.below(6) {
                0 => term.resize(rng.below(40), rng.below(14)),
                1 => lexer.flush_partial(|t| term.advance(&t)),
                2 => term.end_write(),
                _ => {}
            }
        }
        for b in [term.normal(), term.alternate()] {
            for y in 0..b.len() {
                assert!(b.read_line(y, &mut buf), "case {case}: line {y} of {}", b.len());
                let mut s = String::new();
                nmux_term::cells::serialize_row(&buf, Some(7), &mut s);
            }
        }
        let a = term.active();
        assert!(a.cursor_y() < term.rows(), "case {case}");
        assert!(a.len() >= a.base_y() + term.rows(), "case {case}: the screen is whole");
    }
}

#[test]
fn large_counts_finish() {
    let mut term = Terminal::new(80, 24, 100);
    term.write(b"x\x1b[2147483647b\x1b[2147483647L\x1b[2147483647@\x1b[2147483647S\x1b[2147483647I\x1b[2147483647Z");
    term.write(b"\x1b[2147483647;2147483647H\x1b[2147483647X\x1b[2147483647P\x1b[2147483647T\x1b[2147483647M");
    assert_eq!(term.rows(), 24);
}
