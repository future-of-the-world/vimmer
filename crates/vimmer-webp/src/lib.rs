//! Standalone Worker renderer, without the Canvas runtime.
#![cfg(target_arch = "wasm32")]

#[allow(dead_code)] // The desktop and Canvas entry points use the default renderer.
#[path = "../../../src/drawing_image.rs"]
mod drawing_image;
mod hairline;
#[path = "../../../src/ink_svg.rs"]
mod ink_svg;

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn webp(bytes: &[u8]) -> Result<Vec<u8>, String> {
    drawing_image::webp_with(bytes, hairline::render).map_err(|error| error.to_string())
}
