//! Browser paste handoff and menu admission against the last public fullmap paint.
use crate::map_view::{InspectIntent, MapScene, Projection};
use bevy::prelude::*;

struct PaintedFullmap {
    size: Vec2,
    content: Rect,
    inspect: InspectIntent,
}

impl PaintedFullmap {
    fn new(size: Vec2, scene: MapScene, projection: Projection) -> Option<Self> {
        let content = projection.content;
        if !size.is_finite()
            || size.min_element() <= 0.0
            || !content.min.is_finite()
            || !content.max.is_finite()
            || content.size().min_element() <= 0.0
            || !projection.center.is_finite()
            || !projection.pitch.is_finite()
            || projection.pitch <= 0.0
        {
            return None;
        }
        Some(Self {
            size,
            content,
            inspect: InspectIntent {
                scene,
                center: projection.center_point(),
                pitch: projection.pitch,
            },
        })
    }

    fn contains_css_point(&self, x: f64, y: f64, width: f64, height: f64) -> bool {
        if !(width.is_finite()
            && height.is_finite()
            && 0.0 < x
            && x < width
            && 0.0 < y
            && y < height)
        {
            return false;
        }
        // Compare in CSS pixels to keep points exactly on a projected edge outside.
        let (w, h) = (f64::from(self.size.x), f64::from(self.size.y));
        let (sx, sy) = (width / w, height / h);
        x > (w * 0.5 + f64::from(self.content.min.x)) * sx
            && x < (w * 0.5 + f64::from(self.content.max.x)) * sx
            && y > (h * 0.5 - f64::from(self.content.max.y)) * sy
            && y < (h * 0.5 - f64::from(self.content.min.y)) * sy
    }
}

#[derive(Default)]
struct MenuInput {
    painted: Option<PaintedFullmap>,
    pending: Option<InspectIntent>,
}

impl MenuInput {
    fn publish(&mut self, size: Vec2, map: Option<(MapScene, Projection)>) {
        self.painted =
            map.and_then(|(scene, projection)| PaintedFullmap::new(size, scene, projection));
    }

    fn admit(&mut self, x: f64, y: f64, width: f64, height: f64) -> bool {
        let Some(painted) = &self.painted else {
            return false;
        };
        if !painted.contains_css_point(x, y, width, height) {
            return false;
        }
        self.pending.get_or_insert(painted.inspect);
        true
    }

    fn take(&mut self) -> Option<InspectIntent> {
        self.pending.take()
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use std::cell::{Cell, RefCell};
    use wasm_bindgen::prelude::wasm_bindgen;

    thread_local! {
        // DOM callbacks and Bevy's web update share the browser main thread.
        static MENU: RefCell<MenuInput> = const { RefCell::new(MenuInput { painted: None, pending: None }) };
        static PASTE: RefCell<Option<String>> = const { RefCell::new(None) };
        static KEY_SCOPE: Cell<u8> = const { Cell::new(0) };
    }

    pub(crate) fn publish_key_scope(doom: bool, fullmap: bool, clear: bool, return_to_hub: bool) {
        // The active binding groups used by the browser's default-action policy.
        KEY_SCOPE.set(
            u8::from(doom)
                | (u8::from(fullmap) << 1)
                | (u8::from(clear) << 2)
                | (u8::from(return_to_hub) << 3),
        );
    }

    #[wasm_bindgen]
    pub fn canvas_key_scope() -> u8 {
        KEY_SCOPE.get()
    }

    pub(crate) fn publish_fullmap(size: Vec2, map: Option<(MapScene, Projection)>) {
        MENU.with_borrow_mut(|input| input.publish(size, map));
    }

    pub(crate) fn take_inspect_intent() -> Option<InspectIntent> {
        MENU.with_borrow_mut(MenuInput::take)
    }

    #[wasm_bindgen]
    pub fn admit_fullmap_menu(x: f64, y: f64, width: f64, height: f64) -> bool {
        MENU.with_borrow_mut(|input| input.admit(x, y, width, height))
    }

    pub(crate) fn take_paste() -> Option<String> {
        PASTE.with_borrow_mut(Option::take)
    }

    #[wasm_bindgen]
    pub fn queue_paste(text: String) {
        if !text.is_empty() && text.len() <= crate::command::MAX_TEXT_BYTES {
            PASTE.with_borrow_mut(|pending| {
                pending.get_or_insert(text);
            });
        }
    }

    #[wasm_bindgen]
    pub fn clear_web_input() {
        MENU.with_borrow_mut(MenuInput::clear);
        take_paste();
    }
}

#[cfg(all(target_arch = "wasm32", feature = "doom"))]
pub(crate) use browser::clear_web_input;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{publish_fullmap, publish_key_scope, take_inspect_intent, take_paste};

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(800.0, 400.0);

    fn paint(revision: u64) -> (MapScene, Projection) {
        (
            MapScene::Journey { revision },
            Projection {
                content: Rect::from_corners(Vec2::new(-300.0, -100.0), Vec2::new(200.0, 50.0)),
                origin: [1_i64 << 55, 0],
                center: Vec2::splat(0.5),
                pitch: 32.0,
                dimensions: None,
            },
        )
    }

    #[test]
    fn menu_hit_requires_painted_content_and_strict_scaled_css_bounds() {
        let mut input = MenuInput::default();
        assert!(!input.admit(200.0, 400.0, 400.0, 800.0));
        input.publish(SIZE, Some(paint(1)));
        // Unequal x/y scaling: logical rectangle becomes CSS (50, 300)..(300, 600).
        for (x, y) in [
            (49.0, 400.0),
            (50.0, 400.0),
            (300.0, 400.0),
            (200.0, 299.0),
            (200.0, 300.0),
            (200.0, 600.0),
            (200.0, 601.0),
            (f64::NAN, 400.0),
        ] {
            assert!(!input.admit(x, y, 400.0, 800.0));
        }
        for (w, h) in [(0.0, 800.0), (400.0, -1.0), (400.0, f64::INFINITY)] {
            assert!(!input.admit(200.0, 400.0, w, h));
        }
        assert!(input.take().is_none());
        assert!(input.admit(50.1, 300.1, 400.0, 800.0));
        input.publish(SIZE, None);
        assert!(!input.admit(200.0, 400.0, 400.0, 800.0));
        input.publish(Vec2::ZERO, Some(paint(1)));
        assert!(!input.admit(200.0, 400.0, 400.0, 800.0));

        let (scene, mut p) = paint(1);
        let size = Vec2::new(960.0, 640.0);
        p.content = crate::map_view::layout(size, Some(scene));
        input.publish(size, Some((scene, p)));
        assert!(!input.admit(942.0, 320.0, 960.0, 640.0));
        assert!(input.admit(941.9, 320.0, 960.0, 640.0));

        let palette = MapScene::Palette { revision: 2 };
        let newly_visible = size.y * 0.5 - p.content.max.y - 1.0;
        assert!(!input.admit(480.0, newly_visible as f64, 960.0, 640.0));
        p.content = crate::map_view::layout(size, Some(palette));
        input.publish(size, Some((palette, p)));
        assert!(input.admit(480.0, newly_visible as f64, 960.0, 640.0));
        assert!(!input.admit(480.0, 40.0, 960.0, 640.0));
    }

    #[test]
    fn menu_keeps_one_clicked_snapshot_and_focus_loss_discards_both_slots() {
        let mut input = MenuInput::default();
        let (scene, p) = paint(1);
        input.publish(SIZE, Some((scene, p)));
        assert!(input.admit(200.0, 400.0, 400.0, 800.0));
        input.publish(SIZE, Some(paint(2)));
        assert!(input.admit(200.0, 400.0, 400.0, 800.0));
        assert_eq!(
            input.take(),
            Some(InspectIntent {
                scene,
                center: p.center_point(),
                pitch: p.pitch,
            })
        );
        assert!(input.take().is_none());
        assert!(input.admit(200.0, 400.0, 400.0, 800.0));
        input.clear();
        assert!(!input.admit(200.0, 400.0, 400.0, 800.0));
        assert!(input.take().is_none());
    }
}
