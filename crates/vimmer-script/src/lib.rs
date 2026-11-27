//! Vimmerscript and VimmerAssembly for empty canvases, without a game or renderer.
mod program;
mod syntax;
mod vma;
#[cfg(feature = "preview-wasm")]
mod wasm;

pub use program::{DEFAULT_COMPILE_MOVES, MAX_BATCH_MOVES, MAX_COUNTER, Step, format, trace};
pub use syntax::{Action, Diagnostic, Direction, MAX_TEXT_BYTES, parse};
pub use vma::{AXES, MAGIC, Point, Stroke, decode_vma};
