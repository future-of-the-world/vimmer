//! Diagnostic fullmap Palette grid builder. No gameplay or ink changes.
use super::Preferences;

pub(super) fn requested(prefs: &Preferences) -> bool {
    #[cfg(target_arch = "wasm32")]
    if REQUESTED.get() {
        return true;
    }
    prefs.compact_palette_grid
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static REQUESTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(target_arch = "wasm32")]
pub(super) fn publish(active: bool) {
    ACTIVE.set(active);
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_set_compact_palette_grid(enabled: bool) {
    REQUESTED.set(enabled);
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_compact_palette_grid_active() -> bool {
    ACTIVE.get()
}
