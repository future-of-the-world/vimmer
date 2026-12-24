//! Standalone Worker renderer, without the Canvas runtime.
#![cfg(target_arch = "wasm32")]

#[allow(dead_code)] // Generic SVG exports are only needed in the app.
#[path = "../../../src/drawing_image.rs"]
mod drawing_image;
#[path = "../../../src/ink_svg.rs"]
mod ink_svg;

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn drawing_id(bytes: &[u8]) -> Result<Vec<u8>, String> {
    vimmer_script::drawing_id(bytes)
        .map(Vec::from)
        .map_err(str::to_string)
}

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn webp(bytes: &[u8]) -> Result<Vec<u8>, String> {
    drawing_image::webp(bytes).map_err(|error| error.to_string())
}
