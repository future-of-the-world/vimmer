use crate::{
    BROWSER_VMA_BYTES, BROWSER_VMA_STROKES, Point, decode_vma, program::trace_with_offsets,
};
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
pub fn compile_vms(source: &str) -> Result<Vec<u8>, String> {
    crate::compile_vms(source).map_err(|e| e.message)
}

#[wasm_bindgen]
pub fn validate_draft_vma(bytes: &[u8]) -> Result<(), String> {
    crate::validate_mint_vma(bytes, BROWSER_VMA_BYTES, BROWSER_VMA_STROKES).map_err(str::to_string)
}

// Return work counters from the canonical check, never from untrusted header hints.
#[wasm_bindgen]
pub fn validate_mint_vma(
    bytes: &[u8],
    max_bytes: usize,
    max_strokes: usize,
) -> Result<Vec<u32>, String> {
    let (strokes, checks) =
        crate::picture::validated_drawing(bytes, max_bytes, max_strokes).map_err(str::to_string)?;
    let vectors = strokes.iter().filter(|s| s.delta[1] != 0).count();
    let dots = strokes.iter().filter(|s| s.is_dot()).count();
    Ok(vec![
        (strokes.len() - vectors) as u32,
        vectors as u32,
        dots as u32,
        checks as u32,
    ])
}

const MAX_PREVIEW_STROKES: usize = 8192;

// x0, y0, x1, y1, then line/start-dot/end-dot bits in a Float64Array.
fn push(out: &mut Vec<f64>, [x, y]: Point, [u, v]: Point, flags: u8) {
    out.extend([x as f64, y as f64, u as f64, v as f64, f64::from(flags)]);
}

#[wasm_bindgen]
pub fn preview_vms(source: &str, with_offsets: bool) -> Result<Vec<f64>, String> {
    if source.len() > 64 * 1024 {
        return Err("Vimmerscript too large for a preview".into());
    }
    let mut out = Vec::new();
    trace_with_offsets(source, MAX_PREVIEW_STROKES, |s, offset| {
        push(&mut out, s.from, s.to, s.ink);
        if with_offsets {
            out.push(offset as f64);
        }
    })
    .map_err(|diagnostic| diagnostic.message)?;
    Ok(out)
}

#[wasm_bindgen]
pub fn preview_vma(bytes: &[u8]) -> Result<Vec<f64>, String> {
    if bytes.len() > BROWSER_VMA_BYTES {
        return Err("VimmerAssembly too large for a preview".into());
    }
    let strokes = decode_vma(bytes, BROWSER_VMA_STROKES)?;
    let mut out = Vec::with_capacity(strokes.len() * 5);
    for s in strokes {
        push(&mut out, s.start, s.end(), if s.is_dot() { 2 } else { 1 });
    }
    Ok(out)
}
