//! The program's output, from the holder's bytes to what each client is sent and what the emulator keeps.

mod emulator;
mod pipeline;
mod tracker;

pub use emulator::{At, Emulator, Keeper, Observer, Pin, Unwritten, UnwrittenLine};
pub use pipeline::{Chunk, Edit, EditKind, HOLD_MAX_BYTES, HOLD_MAX_MS, Pipeline, Reset, rewrite_row};
pub use tracker::{Census, Tracker};
