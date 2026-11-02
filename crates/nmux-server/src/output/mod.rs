//! The program's output, from the holder's bytes to what each client is sent and what the emulator keeps.

mod adapter;
mod emulator;
mod pipeline;
mod snapshot;
mod tracker;
pub mod watermark;

pub use adapter::{ByeExtra, ClientAdapter, ClientFlags, Context, NOTICE_TITLE_MS, Phase, Titles};
pub use emulator::{At, Emulator, Keeper, Observer, Pin, Screen, Unwritten, UnwrittenLine};
pub use pipeline::{Chunk, Edit, EditKind, HOLD_MAX_BYTES, HOLD_MAX_MS, Pipeline, Reset, rewrite_row};
pub use snapshot::{
    Client, Geometry, Join, MainScreen, join_bytes, join_geometry, main_screen, mode_bytes, put_back, redraw,
};
pub use tracker::{Census, Pen, Tracker};
