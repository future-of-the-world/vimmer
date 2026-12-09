//! View-only mobile camera, separate from playback and the drawing's coordinates.
use crate::{
    motion::{CELL, Pose},
    world::{Cell, relative},
};
use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use {crate::map_view::MobileMapInput, js_sys::Function, wasm_bindgen::JsValue};

pub(crate) const MOBILE_ZOOM_FACTORS: [u8; 7] = [1, 2, 3, 5, 10, 20, 30];
const MIN_ZOOM: f32 = 1.0 / MOBILE_ZOOM_FACTORS[MOBILE_ZOOM_FACTORS.len() - 1] as f32;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn mobile_zoom_out_factors() -> Box<[u8]> {
    MOBILE_ZOOM_FACTORS.into()
}

#[derive(Default)]
struct View {
    anchor: Option<(Cell, Vec2)>,
    offset: Vec2,
    zoom: f32,
}

impl View {
    fn set(&mut self, offset: Vec2, zoom: f32) -> bool {
        if !offset.is_finite() || !(MIN_ZOOM..=1.0).contains(&zoom) {
            return false;
        }
        self.offset = offset;
        self.zoom = zoom;
        true
    }

    fn framing(&mut self, pose: &Pose) -> (Vec2, f32) {
        if self.zoom == 0.0 {
            return (pose.camera, 1.0);
        }
        // Capture the followed view on the first adjustment. Keep it anchored to
        // the drawing as playback moves and rebases rendering around Vimmy.
        let (origin, center) = *self.anchor.get_or_insert((pose.origin, pose.camera));
        let limit = Vec2::splat(1_000_000.0);
        let center = center + relative(origin, pose.origin) * CELL + self.offset;
        (center.clamp(-limit, limit), 1.0 / self.zoom)
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
struct MapBridge {
    pending: MobileMapInput,
    last: Option<(bool, bool, bool)>,
    observer: Option<Function>,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static VIEW: std::cell::RefCell<Option<View>> = const { std::cell::RefCell::new(None) };
    static MAP: std::cell::RefCell<MapBridge> = std::cell::RefCell::new(MapBridge::default());
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn enable(read_only: bool) {
    VIEW.with_borrow_mut(|view| *view = read_only.then(View::default));
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn set_mobile_canvas_view(x: f32, y: f32, zoom: f32) {
    let offset = Vec2::new(x, -y); // DOM coordinates grow down.
    let changed =
        VIEW.with_borrow_mut(|view| view.as_mut().is_some_and(|view| view.set(offset, zoom)));
    if changed {
        crate::web_pacing::wake();
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn observe_mobile_fullmap(observer: Function) {
    MAP.with_borrow_mut(|map| {
        map.observer = Some(observer);
        map.last = None;
    });
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn update_mobile_fullmap(open: Option<bool>, x: f32, y: f32, zoom: i8) {
    let pan = Vec2::new(x, -y); // DOM coordinates grow down.
    if !pan.is_finite() || !VIEW.with_borrow(Option::is_some) {
        return;
    }
    MAP.with_borrow_mut(|map| {
        let input = &mut map.pending;
        if open.is_some() {
            *input = MobileMapInput { open, ..default() };
        }
        let limit = Vec2::splat(1_000_000.0);
        input.pan = (input.pan + pan).clamp(-limit, limit);
        let steps = (MOBILE_ZOOM_FACTORS.len() - 1) as i8;
        input.zoom = input.zoom.saturating_add(zoom).clamp(-steps, steps);
    });
    crate::web_pacing::wake();
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn take_map_input() -> MobileMapInput {
    MAP.with_borrow_mut(|map| std::mem::take(&mut map.pending))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn publish_map(open: bool, (can_zoom_out, can_zoom_in): (bool, bool)) {
    let state = Some((open, can_zoom_out, can_zoom_in));
    let observer = MAP.with_borrow_mut(|map| {
        if map.last == state {
            return None;
        }
        map.last = state;
        map.observer.clone()
    });
    if let Some(observer) = observer {
        let _ = observer.call3(
            &JsValue::UNDEFINED,
            &JsValue::from(open),
            &JsValue::from(can_zoom_out),
            &JsValue::from(can_zoom_in),
        );
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn framing(pose: &Pose) -> (Vec2, f32) {
    VIEW.with_borrow_mut(|view| {
        view.as_mut()
            .map_or((pose.camera, 1.0), |view| view.framing(pose))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Motion;

    #[test]
    fn gesture_anchors_the_view_across_playback_rebases() {
        let mut view = View::default();
        let initial = Motion::default().pose(false);
        let mut moved = initial;
        moved.origin[0] += 3;
        moved.camera += Vec2::new(10.0, 20.0);
        assert_eq!(view.framing(&moved), (moved.camera, 1.0));
        assert!(view.set(Vec2::new(40.0, -20.0), 0.1));
        let (center, scale) = view.framing(&initial);
        assert_eq!(
            (center, scale),
            (initial.camera + Vec2::new(40.0, -20.0), 10.0)
        );
        assert_eq!(
            view.framing(&moved),
            (center - Vec2::X * (3.0 * CELL), 10.0)
        );
    }

    #[test]
    fn mobile_camera_supports_thirtyfold_zoom_out_but_no_magnification() {
        let mut view = View::default();
        let pose = Motion::default().pose(false);
        for zoom in [0.0, 1.0 / 31.0, 2.0, f32::NAN] {
            assert!(!view.set(Vec2::ZERO, zoom));
        }
        for factor in [1.0, 10.0, 20.0, 30.0] {
            assert!(view.set(Vec2::ZERO, 1.0 / factor));
            assert!((view.framing(&pose).1 - factor).abs() < 0.0001);
        }
    }
}
