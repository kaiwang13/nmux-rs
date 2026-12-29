//! What a server leaves to the next one when the session goes on under that: the screen as it stands at one place in the output,
//! and the modes the program has set, both in the session's record.
//!
//! The next server reads back what the holder's ring has, and that is all of it as long as the ring has not wrapped. Once it has,
//! what the ring begins with is somewhere in the output, in the middle of a sequence perhaps, and what was drawn and set before
//! it is nowhere: a program that only draws what changes would never draw the rest of its screen again. So the screen that was
//! left is put in place where the output gets to that point, and the output goes on from there.
//!
//! A server that crashed leaves only the modes, and one from before there was any of this nothing: then the modes are those the
//! spec says the program sets (`recover.modes`), and a program that draws all of its screen for another size is given one for a
//! moment (`recover.nudge`).

use nmux_wire::Size;
use serde_json::{Value, json};

use super::{Due, Server};
use crate::output::{Client, Join, Pipeline, Tracker, join_bytes, modes_set};

/// How long the program has another size for: longer than a program waits for more changes of it.
const NUDGE_MS: u64 = 400;
/// The most of the ring's beginning that is taken for the rest of a sequence.
const TORN_MAX: usize = 4096;

/// What the server before this one left.
#[derive(Clone, Debug, Default)]
pub struct Left {
    /// The holder's generation it was of.
    generation: u64,
    /// The modes set, as a terminal is told them.
    modes: Option<String>,
    screen: Option<Screen>,
}

/// A screen, and how far into the output it is that of.
#[derive(Clone, Debug)]
struct Screen {
    offset: u64,
    cols: u32,
    rows: u32,
    bytes: String,
}

/// A server that reads back a ring that has wrapped.
#[derive(Debug, Default)]
pub struct Rebuilding {
    /// The first bytes are still to come, which may be the rest of a sequence.
    torn: bool,
    /// The screen to put in place when the output gets there.
    screen: Option<Screen>,
    /// The program is to draw its screen again.
    nudge: bool,
    /// The size it has again once it has seen another.
    back: Option<Size>,
}

impl Left {
    /// From a session's record.
    pub fn from_record(record: &Value) -> Option<Self> {
        let left = record.get("left")?;
        let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
        let size = |v: &Value, k: &str| n(v, k).and_then(|n| u32::try_from(n).ok());
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let screen = left.get("screen").and_then(|s| {
            Some(Screen {
                offset: n(s, "offset")?,
                cols: size(s, "cols")?,
                rows: size(s, "rows")?,
                bytes: text(s, "bytes")?,
            })
        });
        Some(Self { generation: n(left, "gen")?, modes: text(left, "modes"), screen })
    }
}

impl Server {
    /// For the record: the modes, and with `going` the screen.
    pub(super) fn left(&self, going: bool) -> Value {
        if self.repaint || !self.emulator_ready {
            return Value::Null;
        }
        json!({ "gen": self.generation, "modes": modes_set(&self.tracker), "screen": going.then(|| self.screen_left()).flatten() })
    }

    /// The screen, unless it has half a sequence in it.
    fn screen_left(&self) -> Option<Value> {
        let offset = self.shown_to?;
        let (cols, rows) = (self.emulator.cols(), self.emulator.rows());
        // over a screen that is empty and has the cursor at its start, with every mode said
        let client = Client { rows, cols, cursor_row: Some(0), alt: Some(false), ..Client::default() };
        let bytes = join_bytes(Join {
            emulator: &self.emulator,
            tracker: &self.tracker,
            banner: |_| None,
            client,
            history_limit: Some(0),
            history_from: 0,
        });
        let bytes = String::from_utf8(bytes).ok()?;
        Some(json!({ "offset": offset, "cols": cols, "rows": rows, "bytes": bytes }))
    }

    /// A ring that begins at `start` and ends at `end`, not at the start of the output, is about to be read back.
    pub(super) fn rebuild(&mut self, start: u64, end: u64) {
        let left = self.left_behind.take().filter(|l| l.generation == self.generation).unwrap_or_default();
        let asked = self.spec.recover.clone().unwrap_or_default();
        let screen = left.screen.filter(|s| (start..=end).contains(&s.offset));
        let nudge = screen.is_none() && asked.nudge;
        if let Some(modes) = left.modes.or(asked.modes) {
            self.set_as(&modes);
        }
        self.rebuilding = Rebuilding { torn: true, screen, nudge, back: None };
    }

    /// The program's output, once more or for the first time: what was left is put in place on the way.
    pub(super) fn output(&mut self, offset: u64, bytes: &[u8]) {
        let mut whole;
        let mut bytes = bytes;
        if self.rebuilding.torn {
            self.rebuilding.torn = false;
            let torn = bytes.iter().take(TORN_MAX).position(|b| matches!(b, 0x1b | b'\r' | b'\n'));
            whole = bytes.to_vec();
            whole[..torn.unwrap_or(bytes.len().min(TORN_MAX))].fill(0); // which is nothing to a terminal
            bytes = &whole;
        }
        let mut offset = offset;
        let end = offset + bytes.len() as u64;
        if let Some(screen) = self.rebuilding.screen.take_if(|s| s.offset <= end) {
            let at = usize::try_from(screen.offset.saturating_sub(offset)).unwrap_or(0).min(bytes.len());
            self.take_output(offset, &bytes[..at]);
            self.put_in_place(&screen);
            offset += at as u64;
            bytes = &bytes[at..];
        }
        self.take_output(offset, bytes);
    }

    fn take_output(&mut self, offset: u64, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(mut p) = self.pipeline.take() else { return };
        let chunks = p.process(&mut self.tracker, offset, bytes, self.now.time);
        self.pipeline = Some(p);
        self.chunks(chunks);
    }

    fn put_in_place(&mut self, screen: &Screen) {
        if (screen.cols as usize, screen.rows as usize) != (self.emulator.cols(), self.emulator.rows()) {
            self.rebuilding.nudge = self.spec.recover.as_ref().is_some_and(|r| r.nudge);
            return;
        }
        let mut told = Tracker::new(screen.cols, screen.rows);
        let mut p = Pipeline::new(false, 0, None, false);
        let mut chunks = p.process(&mut told, 0, screen.bytes.as_bytes(), self.now.time);
        chunks.extend(p.flush(&mut told, self.now.time));
        self.emulator.put_in_place(&chunks, self.now.wall_ms);
        self.tracker.take_over(told);
    }

    /// The modes, before anything is read back: what comes may change them.
    fn set_as(&mut self, modes: &str) {
        let mut told = Tracker::new(self.tracker.pty_cols, self.tracker.pty_rows);
        let mut p = Pipeline::new(false, 0, None, false);
        let _ = p.process(&mut told, 0, modes.as_bytes(), self.now.time);
        self.tracker.modes = told.modes;
        self.emulator.set_as(modes.as_bytes());
    }

    /// All of it is back. A program whose screen is not is given another width for a moment, for which it draws all of it.
    pub(super) fn rebuilt(&mut self) {
        if !std::mem::take(&mut self.rebuilding.nudge) || self.pty.cols < 3 {
            return;
        }
        self.rebuilding.back = Some(self.pty);
        self.resize_pty(Size { cols: self.pty.cols - 1, rows: self.pty.rows });
        self.set_timer(NUDGE_MS, Due::Nudge);
    }

    /// Its own size again, unless a terminal has given it another meanwhile.
    pub(super) fn nudged(&mut self) {
        if let Some(size) = self.rebuilding.back.take()
            && self.pty == (Size { cols: size.cols - 1, rows: size.rows })
        {
            self.resize_pty(size);
            self.arbiter_changed();
        }
    }
}
