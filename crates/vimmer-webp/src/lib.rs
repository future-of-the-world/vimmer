//! Standalone Worker renderer, without the Canvas runtime.
#![cfg(target_arch = "wasm32")]

#[path = "../../../src/drawing_image.rs"]
mod drawing_image;
#[path = "../../../src/ink_svg.rs"]
mod ink_svg;

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn webp(bytes: &[u8]) -> Result<Vec<u8>, String> {
    drawing_image::webp(bytes).map_err(|error| error.to_string())
}
