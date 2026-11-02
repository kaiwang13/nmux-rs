//! What is drawn into a terminal beside the session's own output, `ambient.js`: a faint picture behind it while nothing
//! happens, and a line in its scrollback when a new day starts. Neither is part of the session, and neither may end up in
//! a terminal's scrollback by accident.
//!
//! This side decides what to draw and when, because only it knows which cells are empty. The client draws it and takes it
//! back before any output, an overlay or leaving, because only the client knows what its terminal shows. So this draws only
//! for a client that asked to, into a terminal the pty's size, with the session quiet and on its main screen, and with
//! nothing set that would make writing a cell do anything else.

use std::fmt::Write as _;

use nmux_term::{LineBuf, cells};
use nmux_time::{Zone, day_of, month_short, wall, zone, zone_label};
use nmux_wire::Control;

use super::{ConnId, Due, Server};
use crate::config::OverlayConfig;
use crate::output::watermark::{Run, Text, picture, tint};
use crate::output::{Phase, main_screen, put_back, redraw};

const TICK_MS: u64 = 1000;
/// Nothing is drawn while a session prints: only once it has been quiet this long.
const QUIET_MS: u64 = 1500;
const SYNC_MODE: u32 = 2026;
const ORIGIN_MODE: u32 = 6;
/// How far the tint is from the background towards the foreground.
const TINT_STRENGTH: f64 = 0.09;

/// What the picture and the day lines need.
#[derive(Debug)]
pub struct Ambient {
    watermark: bool,
    day_lines: bool,
    zone: Zone,
    on: bool,
}

impl Ambient {
    /// What the overlay section of the configuration asks for.
    pub fn new(overlay: &OverlayConfig) -> Self {
        Self {
            watermark: overlay.watermark,
            day_lines: overlay.day_lines,
            zone: zone(overlay.time_zone.as_deref()),
            on: false,
        }
    }
}

/// What has been drawn behind one terminal.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    shown: String,
    day: String,
    dirty: bool,
}

impl Drawn {
    /// Output went to the terminal, and its client took back what was drawn first.
    pub fn overwritten(&mut self) {
        self.shown.clear();
    }
}

/// The first `units` UTF-16 units of a line, as JavaScript's `slice` cuts it.
fn cut_units(s: &str, units: usize) -> String {
    let mut n = 0;
    s.chars()
        .take_while(|c| {
            n += c.len_utf16();
            n <= units
        })
        .collect()
}

impl Server {
    pub(super) fn ambient_start(&mut self) {
        if self.ambient.watermark || self.ambient.day_lines {
            self.ambient.on = true;
            self.set_timer(TICK_MS, Due::Ambient);
        }
    }

    pub(super) fn ambient_stop(&mut self) {
        self.ambient.on = false;
    }

    /// The terminal changed size, so what was drawn may have moved with the text around it: the screen is written over once
    /// things are quiet.
    pub(super) fn ambient_moved(&mut self, conn: ConnId) {
        let Some(c) = self.clients.get_mut(&conn) else { return };
        if c.ambient.shown.is_empty() {
            return;
        }
        c.ambient.shown.clear();
        c.ambient.dirty = true;
    }

    pub(super) fn ambient_tick(&mut self) {
        if !self.ambient.on {
            return;
        }
        self.set_timer(TICK_MS, Due::Ambient);
        if self.now.time.since(self.last_output_at) < QUIET_MS || !self.drawable() {
            return;
        }
        let conns: Vec<ConnId> = self.clients.keys().copied().collect();
        for conn in conns {
            self.look(conn);
        }
    }

    /// Whether writing into a cell now does exactly that and nothing else.
    fn drawable(&self) -> bool {
        let modes = &self.tracker.modes;
        if self.tracker.alt
            || self.pipeline.as_ref().is_some_and(|p| !p.quiescent())
            || modes.raw(SYNC_MODE) == 1
            || modes.raw(ORIGIN_MODE) == 1
            || self.emulator.term().modes().insert
        {
            return false;
        }
        let (top, bottom) = self.emulator.margins();
        let s = main_screen(&self.emulator, &self.tracker);
        // a fixed emulator is wider than what a terminal shows
        let cols = self.pty.cols as usize;
        if self.emulator.tracking() {
            top == 0 && bottom + 1 == s.rows && s.cursor_col < cols
        } else {
            s.cursor_col < cols
        }
    }

    fn look(&mut self, conn: ConnId) {
        let Some(c) = self.clients.get(&conn) else { return };
        let a = &c.adapter;
        if !c.hello.flags.paint() || a.closed || c.joining.is_some() {
            return;
        }
        if a.phase != Phase::Live || a.behind || !a.out.is_empty() || a.cols != self.pty.cols || a.rows != self.pty.rows
        {
            return;
        }
        let colors = c.hello.colors.clone();
        let cols = a.cols as usize;
        let now = self.now.wall_ms;
        let day = day_of(now, &self.ambient.zone);
        let name = self.name();
        let Some(c) = self.clients.get_mut(&conn) else { return };
        let st = &mut c.ambient;
        if self.ambient.day_lines && !st.day.is_empty() && st.day != day.key {
            st.day = day.key;
            let line = format!("── {} · {} · {name} ──", day.words, self.ambient.zone.name());
            self.ambient_redraw(conn, Some(&cut_units(&line, cols.saturating_sub(1))));
            return;
        }
        st.day = day.key;
        if st.dirty {
            self.ambient_redraw(conn, None);
            return;
        }
        if !self.ambient.watermark {
            return;
        }
        let Some(color) = tint(colors.as_ref(), TINT_STRENGTH) else { return };
        let zone = &self.ambient.zone;
        let w = wall(now, zone);
        let text = Text {
            time: format!("{:02}:{:02}", w.hour, w.minute),
            date: format!("{} {} {}", w.weekday.chars().take(3).collect::<String>(), w.day, month_short(now, zone)),
            detail: format!("{} {name}", zone_label(now, zone)),
        };
        let key = format!("{}|{}|{}|{}x{}", text.time, text.date, text.detail, self.pty.cols, self.pty.rows);
        if self.clients.get(&conn).is_some_and(|c| c.ambient.shown == key) {
            return;
        }
        let Some((bytes, undo)) = self.paint(&text, &color) else { return };
        let (cols, rows) = (self.pty.cols, self.pty.rows);
        let Some(c) = self.clients.get_mut(&conn) else { return };
        c.adapter.send_control(&Control::Paint { bytes, undo, cols, rows });
        c.ambient.shown = key;
    }

    fn ambient_redraw(&mut self, conn: ConnId, line_above: Option<&str>) {
        let bytes = redraw(&self.emulator, &self.tracker, line_above);
        let cap = self.config.clients.queue_cap_bytes;
        let Some(c) = self.clients.get_mut(&conn) else { return };
        c.ambient.shown.clear();
        c.ambient.dirty = false;
        c.adapter.underneath(&bytes, cap);
    }

    /// The picture, in the cells it can go in: empty ones, with nothing in them and nothing set on them, not under the
    /// cursor, and with an empty cell either side, because a terminal may draw a character wider than it is measured here,
    /// and erasing half of one erases all of it. What draws it and what takes it back.
    fn paint(&self, text: &Text, color: &str) -> Option<(String, String)> {
        let s = main_screen(&self.emulator, &self.tracker);
        let cols = self.pty.cols as usize;
        let normal = self.emulator.normal();
        let mut line = LineBuf::new();
        let mut chars = String::new();
        let mut key = String::new();
        let mut free: Vec<Run> = Vec::new();
        for run in picture(text, cols, s.rows) {
            if !normal.read_line(s.top + run.row, &mut line) {
                continue;
            }
            let mut blank = |x: isize| -> bool {
                let Ok(x) = usize::try_from(x) else { return true };
                if x >= cols {
                    return true;
                }
                if run.row == s.cursor_row && x == s.cursor_col {
                    return false;
                }
                let cell = line.cell(x);
                chars.clear();
                line.chars(x, &mut chars);
                key.clear();
                cells::attr_key(cell.attr, &mut key);
                cell.width() == 1 && (chars.is_empty() || chars == " ") && key.is_empty()
            };
            let mut start: Option<usize> = None;
            for x in run.col..=run.col + run.len {
                let xi = isize::try_from(x).unwrap_or(isize::MAX);
                let empty = x < run.col + run.len && blank(xi - 1) && blank(xi) && blank(xi + 1);
                match (empty, start) {
                    (true, None) => start = Some(x),
                    (false, Some(from)) => {
                        free.push(Run { row: run.row, col: from, len: x - from });
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        if free.is_empty() {
            return None;
        }
        let mut erase = String::new();
        for r in &free {
            let _ = write!(erase, "\x1b[{};{}H\x1b[{}X", r.row + 1, r.col + 1, r.len);
        }
        let back = put_back(&self.emulator, &self.tracker);
        // erased in a colour rather than written with spaces: a cell left empty holds nothing a terminal would keep
        Some((format!("\x1b[?25l\x1b[0;{color}m{erase}{back}"), format!("\x1b[?25l\x1b[0m{erase}{back}")))
    }
}
