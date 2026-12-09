//! Convert a typeset half-cell mask to Vimmerscript without resizing the text.
use super::{Result, render_grid};
use image::GrayImage;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::render;

pub(crate) const DEFAULT_FIT: u32 = 24;
pub(crate) const MAX_SAMPLES: usize = 4_000_000;
pub(crate) const MAX_EDGE: u32 = 8192;
pub(crate) const MAX_TEXT_BYTES: usize = 16 * 1024;
const THRESHOLD: u8 = 139;

fn mask_size(w: u32, h: u32) -> Result<usize> {
    let area = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE || area > MAX_SAMPLES as u64 {
        return Err("Text drawing is too large; use fewer symbols or a smaller fit.".into());
    }
    Ok(area as usize)
}

pub(crate) fn render_mask(w: u32, h: u32, mut alpha: Vec<u8>) -> Result<String> {
    if mask_size(w, h)? != alpha.len() {
        return Err("Invalid text drawing mask.".into());
    }
    if !alpha.iter().any(|&a| a > 255 - THRESHOLD) {
        return Err("The text has no drawable ink.".into());
    }
    alpha.iter_mut().for_each(|a| *a = 255 - *a);
    let gray = GrayImage::from_raw(w, h, alpha).expect("validated mask dimensions");
    render_grid(&gray, THRESHOLD)
}
