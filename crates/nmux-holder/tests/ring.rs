//! `test/unit/ring.test.js`, and the reads that copy nothing, which the holder sends from.

use nmux_holder::{Gap, Ring, ZeroCapacity};

#[test]
fn push_returns_start_offsets_and_read_from_returns_everything_kept() {
    let mut r = Ring::new(16).unwrap();
    assert_eq!(r.push(b"hello "), 0);
    assert_eq!(r.push(b"world"), 6);
    assert_eq!((r.start(), r.end()), (0, 11));
    let x = r.read_from(0, usize::MAX);
    assert_eq!((x.offset, x.bytes.as_slice(), x.gap), (0, &b"hello world"[..], None));
    assert_eq!(r.read_from(6, usize::MAX).bytes, b"world");
    assert_eq!(r.read_from(11, usize::MAX).bytes, b"");
}

#[test]
fn wrapping_keeps_the_last_capacity_bytes_and_reports_a_gap_for_older_offsets() {
    let mut r = Ring::new(8).unwrap();
    r.push(b"abcdef");
    r.push(b"ghijkl");
    assert_eq!((r.start(), r.end()), (4, 12));
    let x = r.read_from(0, usize::MAX);
    assert_eq!(x.gap, Some(Gap { from: 0, to: 4 }));
    assert_eq!(x.offset, 4);
    assert_eq!(x.bytes, b"efghijkl");
    assert_eq!(r.read_from(10, usize::MAX).bytes, b"kl");
}

#[test]
fn one_push_larger_than_the_capacity_keeps_its_tail() {
    let mut r = Ring::new(4).unwrap();
    assert_eq!(r.push(b"0123456789"), 0);
    assert_eq!(r.start(), 6);
    assert_eq!(r.read_from(0, usize::MAX).bytes, b"6789");
}

#[test]
fn read_from_honours_max_bytes_and_capacity_must_be_positive() {
    let mut r = Ring::new(32).unwrap();
    r.push(b"abcdefghij");
    let x = r.read_from(2, 3);
    assert_eq!((x.offset, x.bytes.as_slice()), (2, &b"cde"[..]));
    assert_eq!(Ring::new(0).unwrap_err(), ZeroCapacity);
}

#[test]
fn a_chunk_is_a_slice_of_the_ring_and_stops_where_it_wraps() {
    let mut r = Ring::new(8).unwrap();
    r.push(b"abcdef");
    r.push(b"ghij");
    let (offset, bytes, gap) = r.chunk_from(0, 100);
    assert_eq!((offset, bytes, gap), (2, &b"cdefgh"[..], Some(Gap { from: 0, to: 2 })));
    assert_eq!(r.chunk_from(6, 100), (6, &b"gh"[..], None), "up to the end of the buffer");
    assert_eq!(r.chunk_from(8, 100), (8, &b"ij"[..], None), "and on from its start");
    let (offset, bytes, _) = r.chunk_from(3, 2);
    assert_eq!((offset, bytes), (3, &b"de"[..]));
    assert_eq!(r.chunk_from(10, 5).1, b"");
    assert_eq!(r.chunk_from(99, 5), (10, &b""[..], None), "past the end is the end");
}
