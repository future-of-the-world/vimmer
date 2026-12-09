//! Browser paste handoff and menu admission against the last public fullmap paint.
use crate::{
    buffer::ClipboardCommands,
    convert::MAX_CLIPBOARD_BYTES,
    map_view::{InspectIntent, MapScene, Projection},
};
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

pub(crate) enum Paste {
    Text(ClipboardCommands),
    Image(Vec<u8>),
    #[cfg(target_arch = "wasm32")]
    TextDrawing(String),
}

enum PendingPaste {
    Reading(u32),
    Ready(Paste),
}

#[derive(Default)]
struct PasteSlot {
    ticket: u32,
    pending: Option<PendingPaste>,
}

impl PasteSlot {
    fn queue_text(&mut self, text: &str) -> bool {
        if self.pending.is_some() {
            return true; // An earlier paste already owns the slot.
        }
        let Some(commands) = ClipboardCommands::parse(text) else {
            return false;
        };
        self.pending = Some(PendingPaste::Ready(Paste::Text(commands)));
        true
    }

    fn begin_image(&mut self, byte_len: f64) -> u32 {
        if self.pending.is_some() || !(1.0..=MAX_CLIPBOARD_BYTES as f64).contains(&byte_len) {
            return 0;
        }
        self.ticket = self.ticket.wrapping_add(1).max(1);
        self.pending = Some(PendingPaste::Reading(self.ticket));
        self.ticket
    }

    fn finish_image(&mut self, ticket: u32, bytes: Vec<u8>) {
        if matches!(self.pending, Some(PendingPaste::Reading(active)) if active == ticket) {
            self.pending = (!bytes.is_empty() && bytes.len() <= MAX_CLIPBOARD_BYTES)
                .then_some(PendingPaste::Ready(Paste::Image(bytes)));
        }
    }

    fn take(&mut self) -> Option<Paste> {
        if !matches!(self.pending, Some(PendingPaste::Ready(_))) {
            return None;
        }
        match self.pending.take() {
            Some(PendingPaste::Ready(paste)) => Some(paste),
            _ => unreachable!(),
        }
    }

    fn clear(&mut self) {
        self.pending = None;
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use std::cell::{Cell, RefCell};
    use wasm_bindgen::prelude::wasm_bindgen;

    const TEXT_READY: u8 = 64;

    thread_local! {
        // DOM callbacks and Bevy's web update share the browser main thread.
        static MENU: RefCell<MenuInput> = const { RefCell::new(MenuInput { painted: None, pending: None }) };
        static PASTE: RefCell<PasteSlot> = const { RefCell::new(PasteSlot { ticket: 0, pending: None }) };
        static KEY_SCOPE: Cell<u8> = const { Cell::new(0) };
        static INPUT_RESET: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn publish_key_scope(
        doom: bool,
        fullmap: bool,
        clear: bool,
        return_to_hub: bool,
        return_to_site: bool,
        typed_directions: bool,
        text_ready: bool,
    ) {
        // The active binding groups used by the browser's default-action policy.
        KEY_SCOPE.set(
            u8::from(doom)
                | (u8::from(fullmap) << 1)
                | (u8::from(clear) << 2)
                | (u8::from(return_to_hub) << 3)
                | (u8::from(return_to_site) << 4)
                | (u8::from(typed_directions) << 5)
                | (u8::from(text_ready) * TEXT_READY),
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
        let admitted = MENU.with_borrow_mut(|input| input.admit(x, y, width, height));
        if admitted {
            crate::web_pacing::wake();
        }
        admitted
    }

    pub(crate) fn take_paste() -> Option<Paste> {
        PASTE.with_borrow_mut(PasteSlot::take)
    }

    pub(crate) fn clear_paste() {
        PASTE.with_borrow_mut(PasteSlot::clear);
    }

    #[wasm_bindgen]
    pub fn queue_paste(text: &str) -> bool {
        let admitted = PASTE.with_borrow_mut(|slot| slot.queue_text(text));
        if admitted {
            crate::web_pacing::wake();
        }
        admitted
    }

    #[wasm_bindgen]
    pub fn text_drawing_limits() -> Box<[u32]> {
        use crate::convert::text::*;
        Box::new([
            DEFAULT_FIT,
            MAX_TEXT_BYTES as u32,
            MAX_EDGE,
            MAX_SAMPLES as u32,
        ])
    }

    #[wasm_bindgen]
    pub fn queue_text_drawing(w: u32, h: u32, alpha: Vec<u8>) -> Result<(), String> {
        if KEY_SCOPE.get() & TEXT_READY == 0 {
            return Err("Wait for Vimmy to finish before drawing text.".into());
        }
        let source =
            crate::convert::text::render_mask(w, h, alpha).map_err(|error| error.to_string())?;
        PASTE.with_borrow_mut(|slot| {
            slot.pending = Some(PendingPaste::Ready(Paste::TextDrawing(source)));
        });
        crate::web_pacing::wake();
        Ok(())
    }

    #[wasm_bindgen]
    pub fn begin_image_paste(byte_len: f64) -> u32 {
        PASTE.with_borrow_mut(|slot| slot.begin_image(byte_len))
    }

    #[wasm_bindgen]
    pub fn finish_image_paste(ticket: u32, bytes: Vec<u8>) {
        PASTE.with_borrow_mut(|slot| slot.finish_image(ticket, bytes));
        crate::web_pacing::wake();
    }

    pub(crate) fn take_input_reset() -> bool {
        INPUT_RESET.replace(false)
    }

    #[wasm_bindgen]
    pub fn clear_web_input() {
        MENU.with_borrow_mut(MenuInput::clear);
        clear_paste();
        INPUT_RESET.set(true);
    }
}

#[cfg(all(target_arch = "wasm32", feature = "doom"))]
pub(crate) use browser::clear_web_input;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{
    clear_paste, publish_fullmap, publish_key_scope, take_input_reset, take_inspect_intent,
    take_paste,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_slot_prioritizes_valid_text_and_cancels_stale_image_reads() {
        let mut slot = PasteSlot::default();
        assert!(slot.queue_text("fl"));
        assert_eq!(slot.begin_image(1.0), 0);
        let Some(Paste::Text(ClipboardCommands::Script(commands))) = slot.take() else {
            panic!("text should own the slot");
        };
        assert_eq!(commands.len(), 2);
        assert!(!slot.queue_text("https://example.com/image.png"));
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        assert!(slot.queue_text(svg));
        assert!(
            matches!(slot.take(), Some(Paste::Text(ClipboardCommands::Svg(bytes))) if bytes == svg.as_bytes())
        );
        assert_eq!(slot.begin_image(0.0), 0);
        assert_eq!(slot.begin_image(MAX_CLIPBOARD_BYTES as f64 + 1.0), 0);
        let first = slot.begin_image(1.0);
        assert_ne!(first, 0);
        assert!(slot.take().is_none());
        assert!(slot.queue_text("fl")); // Doesn't replace a read already in flight.
        slot.clear();
        let second = slot.begin_image(1.0);
        assert_ne!(second, first);
        slot.finish_image(first, vec![0]);
        assert!(slot.take().is_none());
        slot.finish_image(second, vec![1]);
        assert!(matches!(slot.take(), Some(Paste::Image(bytes)) if bytes == [1]));
        let failed = slot.begin_image(1.0);
        slot.finish_image(failed, vec![]);
        assert_ne!(slot.begin_image(1.0), 0);
    }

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

        let canvas = MapScene::Canvas { revision: 2 };
        let newly_visible = size.y * 0.5 - p.content.max.y - 1.0;
        assert!(!input.admit(480.0, newly_visible as f64, 960.0, 640.0));
        p.content = crate::map_view::layout(size, Some(canvas));
        input.publish(size, Some((canvas, p)));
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
