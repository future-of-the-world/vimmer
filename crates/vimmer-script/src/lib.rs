//! Vimmerscript and VimmerAssembly for empty canvases, without a game or renderer.
mod decompile;
mod identity;
mod picture;
mod program;
mod syntax;
mod vma;
#[cfg(feature = "preview-wasm")]
mod wasm;

pub use decompile::{decompile_vma, write_charge, write_direction, write_vector};
pub use identity::{drawing_id, geometry_id};
pub use picture::{
    canonical_strokes, compile_vms, compile_with_budget, normalize_strokes, validate_mint_vma,
};
pub use program::{
    DEFAULT_COMPILE_MOVES, MAX_BATCH_MOVES, MAX_COUNTER, Step, format, scale_vector, trace,
};
pub use syntax::{Action, Diagnostic, Direction, LinkState, MAX_TEXT_BYTES, parse};
pub use vma::{MAGIC, Point, Stroke, decode_vma, encode_strokes};

// Browser export, playback and preview bounds; independent of any on-chain mint limits.
pub const BROWSER_VMA_BYTES: usize = 256 * 1024;
pub const BROWSER_VMA_STROKES: usize = 32_768;
