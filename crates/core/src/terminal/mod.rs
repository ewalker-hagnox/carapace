mod error;
mod manager;

pub use error::TerminalError;
pub use manager::{
    CloseReason, Emit, MAX_COLS, MAX_ROWS, MAX_WRITE_BYTES, TerminalEvent, TerminalManager,
};
