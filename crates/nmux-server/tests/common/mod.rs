//! What the tests of the output path share: a history kept in memory, and an emulator fed through a pipeline.
#![allow(dead_code)] // each test file uses some of it

use nmux_io::Time;
use nmux_server::output::{Chunk, Emulator, Keeper, Pipeline, Tracker};

/// A moment that is not 0, which would mean not known: 2 November 2026, 09:00 UTC.
pub const T0: i64 = 1_793_610_000_000;

/// A history that keeps rows in memory, as the spool would write them.
#[derive(Debug, Default)]
pub struct MemKeeper {
    /// Each row, its number, whether it carries on the one before, and its time.
    pub rows: Vec<(u64, String, bool, i64)>,
    pub lines: u64,
    pub failed: bool,
    pub through: Option<u64>,
}

impl Keeper for MemKeeper {
    fn append(&mut self, rows: Vec<String>, wrapped: Vec<bool>, _offset: u64, times: Vec<i64>) -> u64 {
        let first = self.lines;
        self.lines += rows.len() as u64;
        for (i, ((row, wrapped), at)) in rows.into_iter().zip(wrapped).zip(times).enumerate() {
            self.rows.push((first + i as u64, row, wrapped, at));
        }
        first
    }

    fn already_has(&self, offset: u64) -> bool {
        self.through.is_some_and(|t| offset <= t)
    }

    fn through(&self) -> Option<u64> {
        self.through
    }

    fn lines(&self) -> u64 {
        self.lines
    }

    fn failed(&self) -> bool {
        self.failed
    }
}

/// A line of the history as a reader gets it: its first row's number, its text without colours, and its time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptLine {
    pub row: u64,
    pub text: String,
    pub at: i64,
}

impl MemKeeper {
    /// The rows as whole lines.
    pub fn kept(&self) -> Vec<KeptLine> {
        let mut out: Vec<KeptLine> = Vec::new();
        for (row, text, wrapped, at) in &self.rows {
            let text = nmux_history::format::plain(text).into_owned();
            match out.last_mut() {
                Some(last) if *wrapped => last.text.push_str(&text),
                _ => out.push(KeptLine { row: *row, text, at: *at }),
            }
        }
        out
    }
}

/// An emulator fed through a pipeline, with or without a history.
pub struct Fed {
    pub tracker: Tracker,
    pub pipeline: Pipeline,
    pub emulator: Emulator,
    pub keeper: Option<MemKeeper>,
    pub offset: u64,
    pub wall: i64,
}

impl Fed {
    /// A tracking emulator of this size, keeping `scrollback` lines.
    pub fn tracking(cols: u32, rows: u32, scrollback: usize, keep: bool) -> Self {
        let mut emulator = Emulator::new(Some((cols as usize, rows as usize)), scrollback);
        if keep {
            emulator.keep_rows();
        }
        emulator.init(rows as usize, Some(cols as usize));
        Self {
            tracker: Tracker::new(cols, rows),
            pipeline: Pipeline::new(false, 0, None, keep),
            emulator,
            keeper: keep.then(MemKeeper::default),
            offset: 0,
            wall: T0,
        }
    }

    /// A fixed emulator for a pty of this many rows.
    pub fn fixed(rows: u32, scrollback: usize, keep: bool) -> Self {
        let mut emulator = Emulator::new(None, scrollback);
        if keep {
            emulator.keep_rows();
        }
        emulator.init(rows as usize, None);
        Self {
            tracker: Tracker::new(120, rows),
            pipeline: Pipeline::new(true, 0, None, keep),
            emulator,
            keeper: keep.then(MemKeeper::default),
            offset: 0,
            wall: T0,
        }
    }

    pub fn feed(&mut self, text: &str) {
        self.feed_bytes(text.as_bytes());
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        let chunks = self.pipeline.process(&mut self.tracker, self.offset, bytes, Time::ZERO);
        self.offset += bytes.len() as u64;
        for c in &chunks {
            self.give(c);
        }
    }

    pub fn give(&mut self, c: &Chunk) {
        let keeper = self.keeper.as_mut().map(|k| k as &mut dyn Keeper);
        self.emulator.feed(c, self.wall, keeper, &mut ());
    }

    /// The pty took this size where the stream is now.
    pub fn resize(&mut self, cols: u32, rows: u32) {
        self.tracker.note_resize(cols, rows, self.offset);
        if let Some(c) = self.pipeline.settle(&mut self.tracker) {
            self.give(&c);
        }
    }

    /// Everything kept, once the program has ended.
    pub fn kept(&mut self) -> Vec<KeptLine> {
        let mut keeper = self.keeper.take().expect("a history");
        self.emulator.spool_rest(self.offset, &mut keeper, &mut ());
        let lines = keeper.kept();
        self.keeper = Some(keeper);
        lines
    }
}

/// A chunk with nothing special in it.
pub fn plain(offset: u64, bytes: &[u8]) -> Chunk {
    Chunk {
        start_offset: offset,
        end_offset: offset + bytes.len() as u64,
        bytes: bytes.to_vec(),
        edits: Vec::new(),
        ground_after: true,
        cut: false,
        wipes: false,
        resets: Vec::new(),
        text: String::new(),
    }
}
