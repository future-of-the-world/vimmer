use crate::{Point, decode_vma, program::trace_with_offsets};
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
pub fn compile_vms(source: &str) -> Result<Vec<u8>, String> {
    crate::compile_vms(source).map_err(|e| e.message)
}

#[wasm_bindgen]
pub fn validate_mint_vma(bytes: &[u8], max_bytes: usize, max_strokes: usize) -> Result<(), String> {
    crate::validate_mint_vma(bytes, max_bytes, max_strokes).map_err(str::to_string)
}

#[wasm_bindgen]
pub fn minted_script(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 8192 {
        return Err("Minted drawing exceeds the gallery limit".into());
    }
    crate::decompile_vma(bytes).map_err(str::to_owned)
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
    if bytes.len() > 256 * 1024 {
        return Err("VimmerAssembly too large for a preview".into());
    }
    let strokes = decode_vma(bytes, MAX_PREVIEW_STROKES)?;
    let mut out = Vec::with_capacity(strokes.len() * 5);
    for s in strokes {
        push(&mut out, s.start, s.end(), if s.len == 0 { 2 } else { 1 });
    }
    Ok(out)
}
