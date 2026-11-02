//! The program's output, from the holder's bytes to what each client is sent and what the emulator keeps.

mod pipeline;
mod tracker;

pub use pipeline::{Chunk, Edit, EditKind, HOLD_MAX_BYTES, HOLD_MAX_MS, Pipeline, Reset};
pub use tracker::{Census, Tracker};
