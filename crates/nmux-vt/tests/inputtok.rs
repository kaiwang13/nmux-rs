//! `test/unit/inputtok.test.js`, with time as a value: each `tick` is what the fake clock's did.

use nmux_vt::InputKind::{self, LoneEsc, PasteData, PasteEnd, PasteStart, Seq};
use nmux_vt::{InputToken, InputTokenizer};

type Toks = Vec<(InputKind, Vec<u8>)>;

fn own(toks: &mut Toks) -> impl FnMut(InputToken<'_>) + '_ {
    |t| toks.push((t.kind, t.bytes.to_vec()))
}

fn seq(bytes: &[u8]) -> (InputKind, Vec<u8>) {
    (Seq, bytes.to_vec())
}

/// A tokenizer with a clock beside it, and the tokens its timers delivered.
struct Harness {
    tok: InputTokenizer,
    now: u64,
    timer_tokens: Toks,
}

impl Harness {
    fn new() -> Self {
        Self::with(InputTokenizer::default())
    }

    fn with(tok: InputTokenizer) -> Self {
        Self { tok, now: 0, timer_tokens: Vec::new() }
    }

    fn feed(&mut self, bytes: &[u8]) -> Toks {
        let mut toks = Vec::new();
        self.tok.feed(bytes, self.now, own(&mut toks));
        toks
    }

    fn tick(&mut self, ms: u64) {
        self.now += ms;
        self.tok.on_timer(self.now, own(&mut self.timer_tokens));
    }

    fn close(&mut self) -> Toks {
        let mut toks = Vec::new();
        self.tok.close(own(&mut toks));
        toks
    }
}

#[test]
fn printables_c0_bytes_and_utf8_characters_are_one_token_each() {
    let mut h = Harness::new();
    let toks = h.feed("a\x03é🙂\x7f\r".as_bytes());
    let bytes: Vec<&[u8]> = vec![b"a", b"\x03", "é".as_bytes(), "🙂".as_bytes(), b"\x7f", b"\r"];
    assert_eq!(toks, bytes.iter().map(|b| seq(b)).collect::<Toks>());
    let mut seqs = Vec::new();
    h.tok.feed("é🙂".as_bytes(), 0, |t| seqs.push(t.seq().into_owned()));
    assert_eq!(seqs, ["é", "🙂"]);
}

#[test]
fn escape_sequence_shapes() {
    let mut h = Harness::new();
    let input = b"\x1b[A\x1b[1;5C\x1bOP\x1b[<0;10;5M\x1b[M !!\x1b]11;rgb:0/0/0\x07\x1bP>|x\x1b\\\x1b\x1b[B\x1b\x1bOA\x1ba\x1b\x1a\x1b\x1bz";
    let expected: [&[u8]; 13] = [
        b"\x1b[A",
        b"\x1b[1;5C",
        b"\x1bOP",
        b"\x1b[<0;10;5M",
        b"\x1b[M !!",
        b"\x1b]11;rgb:0/0/0\x07",
        b"\x1bP>|x\x1b\\",
        b"\x1b\x1b[B",
        b"\x1b\x1bOA",
        b"\x1ba",
        b"\x1b\x1a",
        b"\x1b\x1b",
        b"z",
    ];
    assert_eq!(h.feed(input), expected.iter().map(|b| seq(b)).collect::<Toks>());
}

#[test]
fn sgr_mouse_with_negative_coordinates_stays_one_token() {
    // A drag past the terminal origin reports negative coordinates, so `-` has to keep the parameters going for the `<`
    // prefix. Otherwise the sequence is shredded and its final M or m reads as a keypress.
    let mut h = Harness::new();
    assert_eq!(h.feed(b"\x1b[<0;-5;3M\x1b[<64;-2;-9m"), [seq(b"\x1b[<0;-5;3M"), seq(b"\x1b[<64;-2;-9m")]);
}

#[test]
fn a_byte_that_cannot_continue_a_sequence_ends_it_and_is_looked_at_again() {
    let mut h = Harness::new();
    let expected = [seq(b"\x1b[12"), seq(b"\x1a"), seq(b"\x1bO"), seq(b"\x03"), seq(b"x")];
    assert_eq!(h.feed(b"\x1b[12\x1a\x1bO\x03x"), expected);
}

#[test]
fn partial_csi_and_utf8_are_held_across_feeds_with_no_timer_flush() {
    let mut h = Harness::new();
    assert_eq!(h.feed(b"\x1b[12"), []);
    h.tick(10000);
    assert_eq!(h.timer_tokens, []);
    assert_eq!(h.feed(b"2;5u"), [seq(b"\x1b[122;5u")]);
    assert_eq!(h.feed(b"\xe4\xb8"), []);
    assert_eq!(h.feed(b"\xadq"), [seq(b"\xe4\xb8\xad"), seq(b"q")]);
}

#[test]
fn lone_esc_joins_bytes_that_arrive_before_the_flush_and_is_otherwise_a_token_after_esc_flush_ms() {
    let mut h = Harness::new();
    assert_eq!(h.feed(b"\x1b"), []);
    h.tick(39);
    assert_eq!(h.feed(b"[122;5u"), [seq(b"\x1b[122;5u")], "joined within 40 ms");
    assert_eq!(h.feed(b"ab\x1b").len(), 2);
    h.tick(39);
    assert_eq!(h.timer_tokens, []);
    h.tick(1);
    assert_eq!(h.timer_tokens, [(LoneEsc, b"\x1b".to_vec())]);
    assert_eq!(h.feed(b"[A"), [seq(b"["), seq(b"A")], "after the flush the rest is plain text");
}

#[test]
fn esc_esc_at_the_end_of_a_feed_also_flushes_and_a_new_feed_cancels_the_timer() {
    let mut h = Harness::new();
    h.feed(b"\x1b\x1b");
    h.tick(20);
    assert_eq!(h.feed(b"[B"), [seq(b"\x1b\x1b[B")]);
    h.tick(100);
    assert_eq!(h.timer_tokens, []);
    h.feed(b"\x1b\x1b");
    h.tick(40);
    assert_eq!(h.timer_tokens, [(LoneEsc, b"\x1b\x1b".to_vec())]);
}

#[test]
fn bracketed_paste_start_data_end_with_the_terminator_split_across_feeds() {
    let mut h = Harness::new();
    let a = h.feed(b"x\x1b[200~a\x1ab\x03\x1b[122;5u\x1b[20");
    let start = (PasteStart, b"\x1b[200~".to_vec());
    assert_eq!(a, [seq(b"x"), start, (PasteData, b"a\x1ab\x03\x1b[122;5u".to_vec())]);
    let b = h.feed(b"1~y");
    assert_eq!(b, [(PasteEnd, b"\x1b[201~".to_vec()), seq(b"y")]);
}

#[test]
fn a_paste_idle_for_paste_idle_close_ms_is_closed_with_a_synthetic_end() {
    let mut h = Harness::new();
    h.feed(b"\x1b[200~abc\x1b[2");
    h.tick(1000);
    h.feed(b"0"); // activity re-arms the idle timer, and "0" may still be the terminator
    h.tick(1499);
    assert_eq!(h.timer_tokens, []);
    h.tick(1);
    assert_eq!(h.timer_tokens, [(PasteData, b"\x1b[20".to_vec()), (PasteEnd, b"\x1b[201~".to_vec())]);
    assert_eq!(h.feed(b"\x1a"), [seq(b"\x1a")], "back to key tokenization");
}

#[test]
fn flush_lets_a_held_lone_esc_go_at_once_and_keeps_a_partial_sequence_or_a_paste() {
    let mut h = Harness::new();
    assert_eq!(h.feed(b"a\x1b"), [seq(b"a")]);
    let mut toks = Vec::new();
    h.tok.flush(own(&mut toks));
    assert_eq!(toks, [(LoneEsc, b"\x1b".to_vec())]);
    assert_eq!(h.tok.deadline(), None, "nothing is left for the timer");
    h.tick(1000);
    assert_eq!(h.timer_tokens, []);
    for held in [&b"\x1b[12"[..], b"\x1b[200~pas"] {
        let mut h = Harness::new();
        h.feed(held);
        let mut toks = Vec::new();
        h.tok.flush(own(&mut toks));
        assert!(toks.is_empty(), "{held:?} stays held");
    }
}

#[test]
fn close_ends_an_open_paste_and_drops_held_partial_bytes() {
    let mut h = Harness::new();
    h.feed(b"\x1b[200~pasted");
    assert_eq!(h.close(), [(PasteEnd, b"\x1b[201~".to_vec())]);
    let mut t2 = Harness::new();
    t2.feed(b"\x1b[12");
    assert_eq!(t2.close(), []);
    t2.feed(b"\x1b");
    assert_eq!(t2.close(), []);
    t2.tick(1000);
    assert_eq!(t2.timer_tokens, [], "close cancels the ESC timer");
    h.tick(5000);
    assert_eq!(h.timer_tokens, [], "close cancels the paste timer");
}

#[test]
fn oversized_strings_are_cut_instead_of_held_forever() {
    let mut h = Harness::new();
    let mut input = b"\x1b]".to_vec();
    input.resize(input.len() + 9000, 0x61);
    let toks = h.feed(&input);
    assert_eq!(toks[0].1.len(), 8192);
    assert!(toks[1..].iter().all(|(kind, bytes)| *kind == Seq && bytes.len() == 1));
}

#[test]
fn the_deadline_says_when_a_timer_is_due() {
    let mut h = Harness::new();
    assert_eq!(h.tok.deadline(), None);
    h.now = 100;
    h.feed(b"\x1b");
    assert_eq!(h.tok.deadline(), Some(140));
    h.feed(b"[");
    assert_eq!(h.tok.deadline(), None, "a partial CSI waits for as long as it takes");
    h.feed(b"200~");
    assert_eq!(h.tok.deadline(), Some(1600));
    h.tick(1500);
    assert_eq!(h.tok.deadline(), None);
}

#[test]
fn token_bytes_always_concatenate_back_to_the_input() {
    let alphabet: &[u8] = b"\x1b[O]\\\x071;5u~_M<a\x1a\x03\xe4\xb8\xad20";
    let mut seed = 7u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(48271);
        (seed >> 16) as usize
    };
    for _ in 0..300 {
        let mut input: Vec<u8> = (0..40).map(|_| alphabet[rnd() % alphabet.len()]).collect();
        input.push(b'x');
        let mut tok = InputTokenizer::new(40, 1 << 40);
        let mut joined = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let n = (1 + rnd() % 5).min(input.len() - i);
            tok.feed(&input[i..i + n], 0, |t| joined.extend_from_slice(t.bytes));
            i += n;
        }
        // whatever is still held, an open paste's partial terminator or a partial sequence, is the missing suffix
        assert_eq!(input[..joined.len()], joined, "{input:?}");
        assert_eq!(input[joined.len()..], *tok.held(), "{input:?}");
    }
}
