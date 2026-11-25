//! Diagnostic fullmap Palette grid builder. No gameplay or ink changes.
use super::{
    GRID, GRID_LINE_WIDTH, GRID_MIN_PITCH, Geometry, PAPER, Preferences, Projection, Vec2,
};

pub(super) fn requested(prefs: &Preferences) -> bool {
    #[cfg(target_arch = "wasm32")]
    if REQUESTED.get() {
        return true;
    }
    prefs.compact_palette_grid
}

pub(super) fn terrain(p: Projection, size: Vec2) -> Geometry {
    let mut g = Geometry::default();
    g.rect(-size * 0.5, size * 0.5, PAPER);
    if p.pitch < GRID_MIN_PITCH {
        return g;
    }

    // Palette has no walls. Its opaque paper backdrop replaces the identical
    // per-cell fills. Neighboring pieces of each straight line share exact
    // projected half-cell boundaries; keep the same extreme admitted edges.
    let [lo, hi] = p.visible();
    let low = p.project(Vec2::new(lo[0] as f32 - 0.5, lo[1] as f32 - 0.5));
    let high = p.project(Vec2::new(hi[0] as f32 + 0.5, hi[1] as f32 + 0.5));
    let mut strip = |min: Vec2, max: Vec2| {
        let min = min.max(p.content.min);
        let max = max.min(p.content.max);
        if min.cmplt(max).all() {
            g.rect(min, max, GRID);
        }
    };
    for x in lo[0]..=hi[0] {
        let left = p.project(Vec2::new(x as f32 - 0.5, 0.0)).x;
        strip(
            Vec2::new(left, low.y),
            Vec2::new(left + GRID_LINE_WIDTH, high.y),
        );
    }
    for y in lo[1]..=hi[1] {
        let bottom = p.project(Vec2::new(0.0, y as f32 - 0.5)).y;
        strip(
            Vec2::new(low.x, bottom),
            Vec2::new(high.x, bottom + GRID_LINE_WIDTH),
        );
    }
    g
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
