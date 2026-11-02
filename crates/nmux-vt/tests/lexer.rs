//! `test/unit/lexer.test.js`, and what the Rust lexer adds to it: one slice for a token that spanned feeds, borrowed input,
//! and parameters as numbers.

use nmux_vt::{Csi, HOLD_BYTES, Kind, Lexer, Token};

/// A token that owns its fields, so it can outlive the sink and be compared.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tok {
    kind: &'static str,
    start: u64,
    end: u64,
    raw: Vec<u8>,
    prefix: Option<u8>,
    params: Vec<u8>,
    intermediates: Vec<u8>,
    final_byte: Option<u8>,
    data: Vec<u8>,
}

impl From<Token<'_>> for Tok {
    fn from(t: Token<'_>) -> Self {
        let mut tok = Tok {
            kind: "",
            start: t.start,
            end: t.end(),
            raw: t.raw.to_vec(),
            prefix: None,
            params: Vec::new(),
            intermediates: Vec::new(),
            final_byte: None,
            data: Vec::new(),
        };
        let string = |tok: &mut Tok, kind, data: &[u8]| {
            tok.kind = kind;
            tok.data = data.to_vec();
        };
        match t.kind {
            Kind::Text { .. } => tok.kind = "text",
            Kind::C0(_) => tok.kind = "c0",
            Kind::Partial => tok.kind = "partial",
            Kind::Esc { intermediates, final_byte } => {
                tok.kind = "esc";
                tok.intermediates = intermediates.to_vec();
                tok.final_byte = Some(final_byte);
            }
            Kind::Csi(Csi { prefix, params, intermediates, final_byte, .. }) => {
                tok.kind = "csi";
                tok.prefix = prefix;
                tok.params = params.as_bytes().to_vec();
                tok.intermediates = intermediates.to_vec();
                tok.final_byte = Some(final_byte);
            }
            Kind::Ss3 { final_byte } => {
                tok.kind = "ss3";
                tok.final_byte = Some(final_byte);
            }
            Kind::Osc(data) => string(&mut tok, "osc", data),
            Kind::Dcs(data) => string(&mut tok, "dcs", data),
            Kind::Sos(data) => string(&mut tok, "sos", data),
            Kind::Pm(data) => string(&mut tok, "pm", data),
            Kind::Apc(data) => string(&mut tok, "apc", data),
        }
        tok
    }
}

struct Lexed {
    tokens: Vec<Tok>,
    ground: bool,
    offset: u64,
    consumed: u64,
}

/// Lexes `chunks`, merging adjacent text tokens, because text is emitted eagerly at every feed end by design. Also checks
/// that tokens are contiguous.
fn lex(chunks: &[&[u8]], flush: bool, start_offset: u64) -> Lexed {
    let mut lexer = Lexer::new(start_offset);
    let mut toks: Vec<Tok> = Vec::new();
    let mut ground = true;
    for chunk in chunks {
        ground = lexer.feed(chunk, |t| toks.push(t.into()));
    }
    if flush {
        lexer.flush_partial(|t| toks.push(t.into()));
    }
    let mut pos = start_offset;
    for t in &toks {
        assert_eq!(t.start, pos, "token {} start", t.kind);
        assert_eq!(t.end - t.start, t.raw.len() as u64, "token {} length", t.kind);
        pos = t.end;
    }
    let mut tokens: Vec<Tok> = Vec::new();
    for t in toks {
        match tokens.last_mut() {
            Some(last) if t.kind == "text" && last.kind == "text" => {
                last.raw.extend_from_slice(&t.raw);
                last.end = t.end;
            }
            _ => tokens.push(t),
        }
    }
    Lexed { tokens, ground, offset: lexer.offset(), consumed: pos }
}

/// Every 2-way split, and byte at a time, must equal the whole feed.
fn assert_split_invariant(input: &[u8], name: &str) -> Lexed {
    let whole = lex(&[input], true, 0);
    for i in 1..input.len() {
        let (a, b) = input.split_at(i);
        assert_eq!(lex(&[a, b], true, 0).tokens, whole.tokens, "{name}: split at {i}");
    }
    let bytes: Vec<&[u8]> = input.chunks(1).collect();
    assert_eq!(lex(&bytes, true, 0).tokens, whole.tokens, "{name}: byte at a time");
    whole
}

/// What a corpus entry expects of a token: only the fields it names.
#[derive(Clone, Copy, Default)]
struct Want {
    kind: &'static str,
    raw: Option<&'static [u8]>,
    /// Empty for none.
    prefix: Option<&'static [u8]>,
    params: Option<&'static [u8]>,
    intermediates: Option<&'static [u8]>,
    final_byte: Option<u8>,
    data: Option<&'static str>,
}

fn raw(kind: &'static str, raw: &'static [u8]) -> Want {
    Want { kind, raw: Some(raw), ..Want::default() }
}

fn csi(params: &'static [u8], final_byte: u8) -> Want {
    Want { kind: "csi", params: Some(params), final_byte: Some(final_byte), ..Want::default() }
}

fn csi_full(prefix: &'static [u8], params: &'static [u8], intermediates: &'static [u8], final_byte: u8) -> Want {
    Want { prefix: Some(prefix), intermediates: Some(intermediates), ..csi(params, final_byte) }
}

fn data(kind: &'static str, data: &'static str) -> Want {
    Want { kind, data: Some(data), ..Want::default() }
}

fn esc(intermediates: &'static [u8], final_byte: u8) -> Want {
    Want { kind: "esc", intermediates: Some(intermediates), final_byte: Some(final_byte), ..Want::default() }
}

fn ss3(final_byte: u8) -> Want {
    Want { kind: "ss3", final_byte: Some(final_byte), ..Want::default() }
}

fn check(got: &Tok, want: &Want, context: &str) {
    assert_eq!(got.kind, want.kind, "{context}");
    if let Some(raw) = want.raw {
        assert_eq!(got.raw, raw, "{context} raw");
    }
    if let Some(prefix) = want.prefix {
        assert_eq!(got.prefix.as_slice(), prefix, "{context} prefix");
    }
    if let Some(params) = want.params {
        assert_eq!(got.params, params, "{context} params");
    }
    if let Some(intermediates) = want.intermediates {
        assert_eq!(got.intermediates, intermediates, "{context} intermediates");
    }
    if let Some(final_byte) = want.final_byte {
        assert_eq!(got.final_byte, Some(final_byte), "{context} final");
    }
    if let Some(data) = want.data {
        assert_eq!(String::from_utf8_lossy(&got.data), data, "{context} data");
    }
}

const TITLE: &[u8] = "\x1b]0;título ✳\x07x".as_bytes();
const UTF8: &[u8] = "é中🙂 ok".as_bytes();

fn corpus() -> Vec<(&'static str, &'static [u8], Vec<Want>)> {
    vec![
        ("plain text", b"hello world", vec![raw("text", b"hello world")]),
        (
            "c0 controls split out",
            b"a\r\nb\x07\x08\x7f",
            vec![
                raw("text", b"a"),
                raw("c0", b"\r"),
                raw("c0", b"\n"),
                raw("text", b"b"),
                raw("c0", b"\x07"),
                raw("c0", b"\x08"),
                raw("c0", b"\x7f"),
            ],
        ),
        (
            "CSI SGR and cursor",
            b"\x1b[38;2;1;2;3m\x1b[2K\x1b[1B\x1b[H",
            vec![csi_full(b"", b"38;2;1;2;3", b"", b'm'), csi(b"2", b'K'), csi(b"1", b'B'), csi(b"", b'H')],
        ),
        (
            "CSI private, prefixes and intermediates",
            b"\x1b[?2026$p\x1b[>0q\x1b[<u\x1b[=5u\x1b[2 q",
            vec![
                csi_full(b"?", b"2026", b"$", b'p'),
                csi_full(b">", b"0", b"", b'q'),
                csi_full(b"<", b"", b"", b'u'),
                csi_full(b"=", b"5", b"", b'u'),
                csi_full(b"", b"2", b" ", b'q'),
            ],
        ),
        ("OSC terminated by BEL", TITLE, vec![data("osc", "0;título ✳"), raw("text", b"x")]),
        (
            "OSC terminated by ST",
            b"\x1b]8;;https://x\x1b\\link\x1b]8;;\x1b\\",
            vec![data("osc", "8;;https://x"), raw("text", b"link"), data("osc", "8;;")],
        ),
        (
            "OSC ended by a non-ST ESC",
            b"\x1b]0;t\x1b[m",
            vec![Want { raw: Some(b"\x1b]0;t"), ..data("osc", "0;t") }, csi(b"", b'm')],
        ),
        (
            "DCS XTGETTCAP and XTVERSION reply shape",
            b"\x1bP+q544e\x1b\\\x1bP>|xterm.js(6.0.0)\x1b\\",
            vec![data("dcs", "+q544e"), data("dcs", ">|xterm.js(6.0.0)")],
        ),
        (
            "SOS PM APC",
            b"\x1bXs\x1b\\\x1b^p\x1b\\\x1b_Ga=q\x1b\\",
            vec![data("sos", "s"), data("pm", "p"), data("apc", "Ga=q")],
        ),
        (
            "ESC sequences",
            b"\x1b7\x1b8\x1bc\x1b(B\x1b#8\x1b=\x1b\\",
            vec![
                esc(b"", b'7'),
                esc(b"", b'8'),
                esc(b"", b'c'),
                esc(b"(", b'B'),
                esc(b"#", b'8'),
                esc(b"", b'='),
                esc(b"", b'\\'),
            ],
        ),
        ("SS3", b"\x1bOP\x1bOA", vec![ss3(b'P'), ss3(b'A')]),
        ("UTF-8 2/3/4-byte characters stay whole", UTF8, vec![raw("text", UTF8)]),
        ("invalid UTF-8 bytes are text", b"\xe4A\xbf\xff\xc0", vec![raw("text", b"\xe4A\xbf\xff\xc0")]),
        (
            "CSI interrupted by CAN",
            b"\x1b[12\x18x",
            vec![raw("partial", b"\x1b[12"), raw("c0", b"\x18"), raw("text", b"x")],
        ),
        ("CSI interrupted by ESC", b"\x1b[1\x1b[m", vec![raw("partial", b"\x1b[1"), csi(b"", b'm')]),
        ("ESC ESC", b"\x1b\x1b7", vec![raw("partial", b"\x1b"), esc(b"", b'7')]),
        (
            "OSC interrupted by SUB",
            b"\x1b]0;x\x1ay",
            vec![raw("partial", b"\x1b]0;x"), raw("c0", b"\x1a"), raw("text", b"y")],
        ),
        (
            "reset pattern",
            b"\x1b[H\x1b[2K\x1b[1B\x1b[2K\x1b[1B\x1b[H",
            vec![csi(b"", b'H'), csi(b"2", b'K'), csi(b"1", b'B'), csi(b"2", b'K'), csi(b"1", b'B'), csi(b"", b'H')],
        ),
    ]
}

#[test]
fn corpus_whole_every_split_and_byte_at_a_time() {
    for (name, input, want) in corpus() {
        let whole = assert_split_invariant(input, name);
        assert_eq!(whole.tokens.len(), want.len(), "{name}: {:?}", whole.tokens);
        for (k, (got, want)) in whole.tokens.iter().zip(&want).enumerate() {
            check(got, want, &format!("{name} token {k}"));
        }
        assert_eq!(whole.consumed, input.len() as u64);
    }
}

#[test]
fn the_whole_corpus_concatenated_is_split_invariant_too() {
    let all: Vec<u8> = corpus().iter().flat_map(|(_, input, _)| input.iter().copied()).collect();
    assert_split_invariant(&all, "concatenated corpus");
}

#[test]
fn ground_after_false_while_something_is_held() {
    let mut lexer = Lexer::new(0);
    let mut toks: Vec<Tok> = Vec::new();
    assert!(lexer.feed(b"ok", |_| {}));
    assert!(!lexer.feed(b"\x1b[3", |_| {}));
    assert!(lexer.feed(b"8;5;1m", |t| toks.push(t.into())));
    assert_eq!(toks[0].kind, "csi");
    assert_eq!(toks[0].start, 2);
    assert_eq!(toks[0].raw, b"\x1b[38;5;1m");
    assert!(!lexer.feed(b"\xe4\xb8", |_| {}), "incomplete UTF-8 is held");
    toks.clear();
    assert!(lexer.feed(b"\xad!", |t| toks.push(t.into())));
    assert_eq!(toks.iter().map(|t| &t.raw[..]).collect::<Vec<_>>(), [&b"\xe4\xb8\xad"[..], b"!"]);
    assert!(!lexer.feed(b"\x1b]0;title", |_| {}));
    assert!(!lexer.feed(b"\x1b", |_| {}));
    assert!(lexer.feed(b"\\", |_| {}));
    assert_eq!(lexer.offset(), 2 + 3 + 6 + 2 + 2 + 9 + 1 + 1);
}

#[test]
fn flush_partial_emits_held_bytes_once_and_returns_to_ground() {
    let mut lexer = Lexer::new(1000);
    let mut toks: Vec<Tok> = Vec::new();
    lexer.feed(b"ab", |_| {});
    lexer.flush_partial(|t| toks.push(t.into()));
    assert_eq!(toks, Vec::<Tok>::new());
    lexer.feed(b"\x1b[?20", |_| {});
    lexer.flush_partial(|t| toks.push(t.into()));
    let p = toks.pop().unwrap();
    assert_eq!(p.kind, "partial");
    assert_eq!(p.start, 1002);
    assert_eq!(p.end, 1007);
    assert_eq!(p.raw, b"\x1b[?20");
    lexer.flush_partial(|t| toks.push(t.into()));
    assert_eq!(toks, Vec::<Tok>::new());
    lexer.feed(b"26h", |t| toks.push(t.into()));
    assert_eq!(toks[0].kind, "text", "after a flush the continuation is plain text");
    assert_eq!(toks[0].start, 1007);
}

#[test]
fn start_offset_makes_token_offsets_absolute() {
    let r = lex(&[b"x\x1b[m"], false, 1 << 40);
    assert_eq!(r.tokens[1].start, (1 << 40) + 1);
    assert_eq!(r.offset, (1 << 40) + 4);
    assert!(r.ground);
}

/// A small generator: nothing depends on its numbers, only on the same ones coming each run.
fn lcg(seed: &mut u32) -> usize {
    *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
    (*seed >> 16) as usize
}

#[test]
fn pseudo_random_streams_give_identical_merged_tokens_under_random_chunkings() {
    let alphabet: &[u8] = b"\x1b[]P\\\x07\x18\x1a?>;12mHa $\xe4\xb8\xad\xf0\x9f\r\nO";
    let mut seed = 12345;
    for _ in 0..300 {
        let input: Vec<u8> = (0..60).map(|_| alphabet[lcg(&mut seed) % alphabet.len()]).collect();
        let whole = lex(&[&input], true, 0);
        let mut chunks: Vec<&[u8]> = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let len = (1 + lcg(&mut seed) % 7).min(input.len() - i);
            chunks.push(&input[i..i + len]);
            i += len;
        }
        assert_eq!(lex(&chunks, true, 0).tokens, whole.tokens, "{input:?}");
    }
}

#[test]
fn a_token_in_one_chunk_is_borrowed_from_it() {
    let input = b"text\r\xe4\xb8\xad\x1b[1;2H\x1b]0;t\x07\x1b(B\x1bOP\x1b[?25h";
    let span = input.as_ptr_range();
    let mut seen = 0;
    Lexer::new(0).feed(input, |t| {
        let raw = t.raw.as_ptr_range();
        assert!(span.start <= raw.start && raw.end <= span.end, "{t:?}");
        seen += t.raw.len();
    });
    assert_eq!(seen, input.len());
}

#[test]
fn a_token_split_across_feeds_has_its_raw_bytes_and_fields_in_one_slice() {
    let mut lexer = Lexer::new(0);
    lexer.feed(b"\x1b[3", |_| panic!("nothing is finished yet"));
    lexer.feed(b"8;5", |_| panic!("nothing is finished yet"));
    let mut seen = 0;
    lexer.feed(b";1mz", |t| {
        seen += 1;
        if let Kind::Csi(csi) = t.kind {
            assert_eq!(t.raw, b"\x1b[38;5;1m");
            assert_eq!(csi.params.as_bytes(), b"38;5;1");
            assert_eq!((t.start, t.end()), (0, 9));
        }
    });
    assert_eq!(seen, 2);
}

#[test]
fn text_says_whether_it_is_ascii() {
    let mut kinds = Vec::new();
    let mut lexer = Lexer::new(0);
    lexer.feed(b"plain\rcaf\xc3\xa9\r\xe4\xb8", |t| kinds.push(t.kind == Kind::Text { ascii: true }));
    assert_eq!(kinds, [true, false, false, false]);
    kinds.clear();
    lexer.feed(b"\xad", |t| kinds.push(t.kind == Kind::Text { ascii: false }));
    assert_eq!(kinds, [true]);
}

fn only_csi(input: &[u8], check: impl FnOnce(Csi<'_>)) {
    let mut check = Some(check);
    Lexer::new(0).feed(input, |t| match t.kind {
        Kind::Csi(csi) => (check.take().unwrap())(csi),
        other => panic!("not a CSI: {other:?}"),
    });
}

#[test]
fn parameters_and_subparameters_are_numbers() {
    only_csi(b"\x1b[38:2::1:2:3;;4;99999999999m", |csi| {
        assert!(!csi.malformed);
        let params: Vec<_> = csi.params.iter().collect();
        assert_eq!(params.len(), 4);
        assert!(params[0].has_subparams());
        assert_eq!(params[0].value(), Some(38));
        let subparams: Vec<_> = params[0].subparams().collect();
        assert_eq!(subparams, [Some(38), Some(2), None, Some(1), Some(2), Some(3)]);
        assert_eq!(params[1].value(), None, "empty means the default");
        assert_eq!(csi.params.get(2), Some(4));
        assert_eq!(csi.params.get(3), Some(u32::MAX), "a huge number saturates");
        assert_eq!(csi.params.get(4), None);
    });
}

#[test]
fn no_parameters_is_one_empty_one() {
    only_csi(b"\x1b[m", |csi| {
        assert_eq!(csi.params.iter().count(), 1);
        assert_eq!(csi.params.get(0), None);
    });
}

#[test]
fn a_malformed_csi_keeps_the_node_split_and_says_so() {
    only_csi(b"\x1b[1$2p", |csi| {
        assert_eq!(csi.params.as_bytes(), b"12");
        assert_eq!(csi.intermediates, b"$");
        assert!(csi.malformed, "a parameter after an intermediate");
    });
    only_csi(b"\x1b[1;?2 $q", |csi| {
        assert_eq!(csi.params.as_bytes(), b"1;?2");
        assert_eq!(csi.intermediates, b" $");
        assert!(csi.malformed, "a private marker in the parameters");
        assert_eq!(csi.params.get(1), None, "that is no number");
    });
    only_csi(b"\x1b[?1;2 q", |csi| assert!(!csi.malformed));
}

#[test]
fn a_sequence_that_never_ends_is_let_go_once_it_holds_too_much_and_so_is_the_rest_of_it() {
    let intros: [(&[u8], u8, &[u8]); 4] =
        [(b"\x1bP", b'x', b"\x1b\\"), (b"\x1b]0;", b'x', b"\x1b\\"), (b"\x1b[1", b';', b"m"), (b"\x1b ", b' ', b"F")];
    for (intro, fill, end) in intros {
        let mut lexer = Lexer::new(0);
        let piece = vec![fill; 65536];
        let mut tokens: Vec<Tok> = Vec::new();
        lexer.feed(intro, |t| tokens.push(t.into()));
        let mut fed = intro.len();
        while tokens.is_empty() {
            lexer.feed(&piece, |t| tokens.push(t.into()));
            fed += piece.len();
        }
        let name = String::from_utf8_lossy(intro);
        assert!(
            fed > HOLD_BYTES && fed <= HOLD_BYTES + piece.len(),
            "{name}: let go as soon as a feed takes it past the limit"
        );
        let got: Vec<_> = tokens.iter().map(|t| (t.kind, t.start, t.end)).collect();
        assert_eq!(got, [("partial", 0, fed as u64)], "{name}");
        let mut more: Vec<Tok> = Vec::new();
        assert!(!lexer.feed(&piece, |t| more.push(t.into())), "{name}: the sequence is still going");
        assert_eq!(more, Vec::<Tok>::new(), "{name}: the rest is held again, up to the limit");
        let mut last: Vec<Tok> = Vec::new();
        lexer.feed(&[end, b"ok"].concat(), |t| last.push(t.into()));
        assert_eq!(
            last.iter().map(|t| t.kind).collect::<Vec<_>>(),
            ["partial", "text"],
            "{name}: its end is not a sequence"
        );
        assert_eq!(last[1].raw, b"ok");
        assert_eq!(last[0].end, last[1].start);
        assert_eq!(last[0].start, fed as u64, "{name}: contiguous with what was let go");
    }
}

#[test]
fn a_long_sequence_that_ends_is_still_one_token() {
    let mut lexer = Lexer::new(0);
    let data = vec![b'x'; 4 * 65536];
    let mut tokens: Vec<Tok> = Vec::new();
    for (i, piece) in data.chunks(65536).enumerate() {
        let chunk = if i == 0 { [&b"\x1b]52;c;"[..], piece].concat() } else { piece.to_vec() };
        lexer.feed(&chunk, |t| tokens.push(t.into()));
    }
    lexer.feed(b"\x07", |t| tokens.push(t.into()));
    assert_eq!(tokens.iter().map(|t| t.kind).collect::<Vec<_>>(), ["osc"]);
    assert_eq!(tokens[0].data.len(), data.len() + 5);
}

/// The Node lexer, cut where an ESC that may end the string is the last byte, hands that ESC out twice: in the partial,
/// and again at the start of the next sequence, which then spans more bytes than its offsets say. Here the ESC stays held.
#[test]
fn an_overlong_string_cut_just_after_an_esc_keeps_every_byte_in_one_token() {
    for next in [&b"[mok"[..], b"\\ok", b"\x1bok"] {
        let mut lexer = Lexer::new(0);
        let mut toks: Vec<Tok> = Vec::new();
        let first = [&b"\x1bP"[..], &vec![b'x'; HOLD_BYTES], b"\x1b"].concat();
        assert!(!lexer.feed(&first, |t| toks.push(t.into())));
        assert_eq!(toks.len(), 1);
        assert_eq!(
            (toks[0].kind, toks[0].start, toks[0].end),
            ("partial", 0, first.len() as u64 - 1),
            "the ESC is held"
        );
        lexer.feed(next, |t| toks.push(t.into()));
        lexer.flush_partial(|t| toks.push(t.into()));
        let mut pos = 0;
        for t in &toks {
            assert_eq!(
                (t.start, t.end - t.start),
                (pos, t.raw.len() as u64),
                "{:?}: {t:?}",
                String::from_utf8_lossy(next)
            );
            pos = t.end;
        }
        let all: Vec<u8> = toks.iter().flat_map(|t| t.raw.iter().copied()).collect();
        assert!(all == [&first[..], next].concat(), "every byte once");
        assert!(toks.iter().all(|t| !t.raw.is_empty()));
        assert!(toks[1..].iter().all(|t| !matches!(t.kind, "dcs")), "the end of an overlong string is no string");
    }
}

#[test]
fn an_esc_that_ends_a_feed_after_an_overlong_string_is_let_go_once_not_twice() {
    let mut lexer = Lexer::new(0);
    let mut tokens: Vec<Tok> = Vec::new();
    lexer.feed(&[&b"\x1bP"[..], &vec![b'x'; HOLD_BYTES], b"\x1b"].concat(), |t| tokens.push(t.into()));
    lexer.feed(b"7hello", |t| tokens.push(t.into()));
    assert_eq!(tokens.iter().map(|t| t.kind).collect::<Vec<_>>(), ["partial", "esc", "text"]);
    assert_eq!(
        tokens.iter().map(|t| t.raw.len()).sum::<usize>(),
        HOLD_BYTES + 3 + 6,
        "every byte in exactly one token"
    );
    for pair in tokens.windows(2) {
        assert_eq!(pair[1].start, pair[0].end);
    }
    assert_eq!(tokens[1].raw, b"\x1b7");
}

/// Where the Node lexer still hands out a token with no bytes, after an overlong sequence was let go: its end, or the byte
/// that interrupts it, coming first in the next feed, and a flush with nothing held. None is handed out here.
#[test]
fn no_token_is_ever_empty_after_an_overlong_sequence_is_let_go() {
    let cases: [(&[u8], &[u8], bool); 5] = [
        (b"\x1b[1", b"\x18x", false),
        (b"\x1b ", b"\x80x", false),
        (b"\x1b[1", b"", true),
        (b"\x1bP", b"\x1b[mok", false),
        (b"\x1b]0;", b"\x1b\x1bok", true),
    ];
    for (intro, next, flush) in cases {
        let fill = if intro == b"\x1b[1" {
            b';'
        } else if intro == b"\x1b " {
            b' '
        } else {
            b'x'
        };
        let mut lexer = Lexer::new(0);
        let mut tokens: Vec<Tok> = Vec::new();
        let first = [intro, &vec![fill; HOLD_BYTES]].concat();
        lexer.feed(&first, |t| tokens.push(t.into()));
        lexer.feed(next, |t| tokens.push(t.into()));
        if flush {
            lexer.flush_partial(|t| tokens.push(t.into()));
        }
        let name = String::from_utf8_lossy(next);
        assert!(
            tokens.iter().all(|t| !t.raw.is_empty()),
            "{name}: {:?}",
            tokens.iter().map(|t| (t.kind, t.raw.len())).collect::<Vec<_>>()
        );
        let all: Vec<u8> = tokens.iter().flat_map(|t| t.raw.iter().copied()).collect();
        assert!(all == [&first[..], next].concat(), "{name}: every byte once");
    }
}
