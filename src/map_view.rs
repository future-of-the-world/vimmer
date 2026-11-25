//! Presentation-only navigation, with exact integer origins for unbounded worlds.
use crate::world::{Cell, offset};
use bevy::prelude::*;

// Retained conservative guard: ceil(84*sqrt(2)+2)+2 by ceil(60*sqrt(2)+2)+2.
pub const JOURNEY_SAMPLE_COLUMNS: usize = 123;
pub const JOURNEY_SAMPLE_ROWS: usize = 89;

pub const GRID_MIN_PITCH: f32 = 9.0;
const PALETTE_DEFAULT_PITCH: f32 = 16.0;
// Half-octave steps around the entry pitch, with literal endpoints. The smallest
// stop is the last one that draws cell lines, not a limit on visible world area.
const PALETTE_ZOOM: [f32; 8] = [
    GRID_MIN_PITCH,
    8.0 * std::f32::consts::SQRT_2,
    PALETTE_DEFAULT_PITCH,
    16.0 * std::f32::consts::SQRT_2,
    32.0,
    32.0 * std::f32::consts::SQRT_2,
    64.0,
    80.0,
];

fn palette_zoom(pitch: f32, direction: i32) -> f32 {
    if direction < 0 {
        PALETTE_ZOOM
            .into_iter()
            .rev()
            .find(|&stop| stop < pitch)
            .unwrap_or(PALETTE_ZOOM[0])
    } else {
        PALETTE_ZOOM
            .into_iter()
            .find(|&stop| stop > pitch)
            .unwrap_or(PALETTE_ZOOM[7])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapScene {
    Level {
        revision: u64,
        index: usize,
        bounds: [Cell; 2],
    },
    Journey {
        revision: u64,
    },
    Palette {
        revision: u64,
    },
}
/// Integer position plus a normalized [0,1) local residue. Never accumulate world floats.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapPoint {
    pub cell: Cell,
    pub fraction: Vec2,
}
impl MapPoint {
    pub fn new(cell: Cell, fraction: Vec2) -> Self {
        let whole = fraction.floor();
        Self {
            cell: offset(cell, [whole.x as i64, whole.y as i64]),
            fraction: fraction - whole,
        }
    }
    pub fn shifted(self, delta: Vec2) -> Self {
        Self::new(self.cell, self.fraction + delta)
    }
    pub fn relative(self, origin: Cell) -> Vec2 {
        Vec2::new(
            self.cell[0].wrapping_sub(origin[0]) as f32,
            self.cell[1].wrapping_sub(origin[1]) as f32,
        ) + self.fraction
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    Overview,
    #[default]
    Follow,
    Inspect,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    // I, O, minus, equals, left, right, down, up, toggle follow.
    pub down: [bool; 9],
    pub fresh: [bool; 9],
}
/// Enter Inspect at the public projection the browser admitted, not at the next player point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InspectIntent {
    pub scene: MapScene,
    pub center: MapPoint,
    pub pitch: f32,
}
#[derive(Clone, Copy)]
pub struct Context {
    pub scene: Option<MapScene>,
    pub allowed: bool,
    pub seconds: f32,
    pub content: Rect,
    pub player: MapPoint,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hold {
    #[default]
    Ready,
    Enter(f32),
    Exit(f32),
    Hide(f32),
    Release,
}
#[derive(Resource, Default, Debug)]
pub struct MapState {
    pub active: bool,
    pub framing: Framing,
    pitch: f32,
    center: MapPoint,
    anchor: MapPoint,
    scene: Option<MapScene>,
    hold: Hold,
    blocked: [bool; 9],
    pan_time: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projection {
    pub content: Rect,
    pub origin: Cell,
    pub center: Vec2,
    pub pitch: f32,
    /// Finite level dimensions relative to origin; Journey has no domain boundary.
    pub dimensions: Option<Vec2>,
}
impl Projection {
    pub fn project(self, point: Vec2) -> Vec2 {
        self.content.center() + (point - self.center) * self.pitch
    }
    pub fn visible(self) -> [Cell; 2] {
        let half = self.content.size() / (2.0 * self.pitch);
        let mut low = (self.center - half - Vec2::ONE).floor();
        let mut high = (self.center + half + Vec2::ONE).ceil();
        if let Some(d) = self.dimensions {
            assert!(d.min_element() > 0.0 && d.max_element() <= 84.0 && d.x * d.y <= 5040.0);
            low = low.max(Vec2::splat(-1.0));
            high = high.min(d);
        }
        [[low.x as i64, low.y as i64], [high.x as i64, high.y as i64]]
    }
    pub fn sample_count(self) -> usize {
        let [a, b] = self.visible();
        ((b[0] - a[0] + 1) * (b[1] - a[1] + 1)) as usize
    }
    pub fn center_point(self) -> MapPoint {
        MapPoint::new(self.origin, self.center)
    }
    /// Nearby glyphs preserve exact half bits; distant markers use coarse f64 direction only.
    pub fn marker_point(self, point: MapPoint) -> Vec2 {
        let delta: [f64; 2] = std::array::from_fn(|axis| {
            point.cell[axis].wrapping_sub(self.origin[axis]) as f64 + point.fraction[axis] as f64
                - self.center[axis] as f64
        });
        let maximum = delta[0].abs().max(delta[1].abs());
        let reach = f64::from((self.content.size().max_element() / (2.0 * self.pitch)).max(256.0));
        if maximum <= reach {
            return self.center + Vec2::new(delta[0] as f32, delta[1] as f32);
        }
        let far = reach * 4.0;
        self.center
            + Vec2::new(
                (delta[0] / maximum * far) as f32,
                (delta[1] / maximum * far) as f32,
            )
    }
}
pub struct FooterLayout {
    pub navigation: Vec2,
    pub arrows: [Vec2; 4],
    pub follow: Vec2,
    pub exit: Vec2,
    pub reserved_height: f32,
}

/// Width-only choice: hold progress and overlay visibility never change map space.
pub fn footer_layout(size: Vec2) -> FooterLayout {
    let wide = size.x >= 640.0;
    let left = -size.x * 0.5 + 20.0;
    let bottom = -size.y * 0.5;
    let navigation = Vec2::new(left, bottom + if wide { 20.0 } else { 44.0 });
    FooterLayout {
        navigation,
        arrows: std::array::from_fn(|i| navigation + Vec2::X * (100.0 + i as f32 * 16.0)),
        follow: navigation + Vec2::X * 166.0,
        exit: Vec2::new(size.x * 0.5 - 20.0, bottom + 20.0),
        reserved_height: if wide { 34.0 } else { 58.0 },
    }
}

/// Reserve the scene's header and footer even when Tab hides the overlays.
pub fn layout(size: Vec2, scene: Option<MapScene>) -> Rect {
    let top_inset = if matches!(scene, Some(MapScene::Palette { .. })) {
        // Palette has only the title and mode row (down to 40 design pixels).
        40.0 * crate::scene::ui_scale(size) + 24.0 // Includes the X ruler and its clearance.
    } else {
        crate::scene::header_height(size) + 20.0
    };
    Rect {
        min: Vec2::new(
            -size.x * 0.5 + 38.0,
            -size.y * 0.5 + footer_layout(size).reserved_height,
        ),
        max: Vec2::new(size.x * 0.5 - 18.0, size.y * 0.5 - top_inset),
    }
}
impl MapState {
    fn reset(&mut self) {
        self.framing = Framing::Follow;
        self.pitch = 0.0;
        self.center = self.anchor;
    }
    pub fn reconcile(&mut self, scene: Option<MapScene>, player: MapPoint) {
        if self.scene != scene {
            self.scene = scene;
            if scene.is_none() {
                self.active = false;
            }
            self.anchor = player;
            self.reset();
            self.hold = Hold::Release;
            self.blocked = [true; 9];
            self.pan_time = [0.0; 4];
        }
    }
    fn dimensions(&self) -> Option<Vec2> {
        match self.scene? {
            MapScene::Journey { .. } | MapScene::Palette { .. } => None,
            MapScene::Level { bounds: b, .. } => Some(Vec2::new(
                (i128::from(b[1][0]) - i128::from(b[0][0]) + 1) as f32,
                (i128::from(b[1][1]) - i128::from(b[0][1]) + 1) as f32,
            )),
        }
    }
    // Retained old minimum stop, unchanged maximum and unchanged entry/default pitch.
    fn zoom_range(&self, content: Rect) -> Option<(f32, f32, f32)> {
        let size = content.size();
        if self.scene.is_none() || !size.is_finite() || size.min_element() <= 0.0 {
            return None;
        }
        if let Some(d) = self.dimensions() {
            let fit = (size / d).min_element().min(80.0);
            Some((fit, 80.0, fit))
        } else {
            let mut min = (size / Vec2::new(84.0, 60.0)).max_element();
            if (size / min).x > 84.0 || (size / min).y > 60.0 {
                min = min.next_up();
            }
            Some((min, 80.0_f32.max(min), 16.0_f32.max(min)))
        }
    }
    pub fn projection(&self, context: Context) -> Option<Projection> {
        if !self.active {
            return None;
        }
        let dimensions = self.dimensions();
        let palette = matches!(self.scene, Some(MapScene::Palette { .. }));
        let pitch = if palette {
            let size = context.content.size();
            if !size.is_finite() || size.min_element() <= 0.0 {
                return None;
            }
            if self.pitch == 0.0 {
                PALETTE_DEFAULT_PITCH
            } else {
                self.pitch
            }
        } else {
            let (old_floor, max, default) = self.zoom_range(context.content)?;
            if self.pitch == 0.0 || self.framing == Framing::Overview && dimensions.is_some() {
                default
            } else {
                self.pitch.clamp(old_floor / 2.0_f32.powf(0.25), max)
            }
        };
        if let Some(d) = dimensions {
            let MapScene::Level { bounds, .. } = self.scene? else {
                unreachable!()
            };
            let mut center = match self.framing {
                Framing::Overview => (d - Vec2::ONE) * 0.5,
                Framing::Follow => context.player.relative(bounds[0]),
                Framing::Inspect => self.center.relative(bounds[0]),
            };
            let half = context.content.size() / (pitch * 2.0);
            let mid = (d - Vec2::ONE) * 0.5;
            for axis in 0..2 {
                center[axis] = if half[axis] * 2.0 >= d[axis] {
                    mid[axis]
                } else {
                    center[axis].clamp(half[axis] - 0.5, d[axis] - 0.5 - half[axis])
                };
            }
            Some(Projection {
                content: context.content,
                origin: bounds[0],
                center,
                pitch,
                dimensions,
            })
        } else {
            let center = match self.framing {
                Framing::Overview => self.anchor,
                Framing::Follow => context.player,
                Framing::Inspect => self.center,
            };
            let projection = Projection {
                content: context.content,
                origin: center.cell,
                center: center.fraction,
                pitch,
                dimensions: None,
            };
            if !palette {
                let [lo, hi] = projection.visible();
                assert!(hi[0] - lo[0] < JOURNEY_SAMPLE_COLUMNS as i64);
                assert!(hi[1] - lo[1] < JOURNEY_SAMPLE_ROWS as i64);
            }
            Some(projection)
        }
    }
    pub fn entry_hint(&self) -> String {
        match self.hold {
            Hold::Enter(t) => {
                crate::scene::hold_progress_label("hold i / full map", f64::from(t * 100.0))
            }
            _ => "hold i / full map   o / smaller".into(),
        }
    }
    pub fn normal_hint(&self, preference: i8) -> String {
        match preference {
            3 => self.entry_hint(),
            -1 => match self.hold {
                Hold::Hide(t) => {
                    crate::scene::hold_progress_label("hold o / hide map", f64::from(t * 100.0))
                }
                _ => "i / larger   hold o / hide map".into(),
            },
            _ => "i / larger   o / smaller".into(),
        }
    }
    pub fn follow_hint(&self) -> String {
        format!(
            "\\ {}",
            if self.framing == Framing::Follow {
                "unfollow"
            } else {
                "follow"
            }
        )
    }
    pub fn exit_hint(&self) -> String {
        match self.hold {
            Hold::Exit(t) => {
                crate::scene::hold_progress_label("hold o / return", f64::from(t * 100.0))
            }
            _ => "hold o / return to minimap".into(),
        }
    }
    #[cfg(any(not(target_arch = "wasm32"), test))]
    pub fn advance(&mut self, keys: Keys, context: Context, normal: i8) -> i8 {
        self.advance_with_inspect(keys, context, normal, None)
    }
    /// Returns the normal minimap preference. Gesture cancellation never mutates gameplay.
    pub fn advance_with_inspect(
        &mut self,
        keys: Keys,
        context: Context,
        normal: i8,
        inspect: Option<InspectIntent>,
    ) -> i8 {
        let was_active_in_scene = self.active && self.scene == context.scene;
        self.reconcile(context.scene, context.player);
        for i in 0..9 {
            if !keys.down[i] {
                self.blocked[i] = false;
            }
        }
        let valid = context.allowed
            && context.seconds.is_finite()
            && (0.0..=0.25).contains(&context.seconds);
        if !valid {
            self.blocked = keys.down;
            self.pan_time = [0.0; 4];
            self.hold = Hold::Release;
            return normal;
        }
        let fresh = std::array::from_fn::<_, 9, _>(|i| keys.fresh[i] && !self.blocked[i]);
        let conflict = keys.down[0] && keys.down[1];
        let mut normal = normal;
        if !self.active && !conflict {
            normal = crate::minimap::resize(normal, fresh[0], fresh[1]);
        }
        if conflict {
            self.hold = Hold::Release;
        }
        self.hold = match self.hold {
            Hold::Release if !keys.down[0] && !keys.down[1] => Hold::Ready,
            Hold::Ready
                if !conflict && self.scene.is_some() && !self.active && normal == 3 && fresh[0] =>
            {
                Hold::Enter(0.0)
            }
            Hold::Ready if !conflict && self.active && fresh[1] => Hold::Exit(0.0),
            Hold::Ready
                if !conflict
                    && self.scene.is_some()
                    && !self.active
                    && normal == -1
                    && fresh[1] =>
            {
                Hold::Hide(0.0)
            }
            Hold::Enter(t) if !conflict && keys.down[0] => {
                if t + context.seconds >= 1.0 {
                    self.active = true;
                    self.anchor = context.player;
                    self.reset();
                    self.blocked = keys.down;
                    Hold::Release
                } else {
                    Hold::Enter(t + context.seconds)
                }
            }
            Hold::Exit(t) if !conflict && keys.down[1] => {
                if t + context.seconds >= 1.0 {
                    self.active = false;
                    self.blocked = keys.down;
                    Hold::Release
                } else {
                    Hold::Exit(t + context.seconds)
                }
            }
            Hold::Hide(t) if !conflict && keys.down[1] => {
                if t + context.seconds >= 1.0 {
                    normal = crate::minimap::HIDDEN_SIZE;
                    self.blocked = keys.down;
                    Hold::Release
                } else {
                    Hold::Hide(t + context.seconds)
                }
            }
            Hold::Enter(_) | Hold::Exit(_) | Hold::Hide(_) if !keys.down[0] && !keys.down[1] => {
                Hold::Ready
            }
            Hold::Enter(_) | Hold::Exit(_) | Hold::Hide(_) => Hold::Release,
            other => other,
        };
        if !self.active {
            return normal;
        }
        let Some(p) = self.projection(context) else {
            return normal;
        };
        self.center = p.center_point();
        self.pitch = p.pitch;
        if fresh[8] {
            self.framing = if self.framing == Framing::Follow {
                Framing::Inspect
            } else {
                Framing::Follow
            };
            self.blocked[8] = true;
        } else if was_active_in_scene
            && self.framing != Framing::Inspect
            && let Some(inspect) = inspect.filter(|intent| Some(intent.scene) == self.scene)
        {
            // Follow may already have moved past the projection the player clicked.
            self.framing = Framing::Inspect;
            self.center = inspect.center;
            self.pitch = inspect.pitch;
        }
        let zoom = if keys.down[2] && keys.down[3] {
            0
        } else {
            i32::from(fresh[3]) - i32::from(fresh[2])
        };
        if zoom != 0 {
            if self.framing == Framing::Overview {
                self.framing = Framing::Inspect;
            }
            self.pitch = if matches!(self.scene, Some(MapScene::Palette { .. })) {
                palette_zoom(self.pitch, zoom)
            } else {
                let (old_floor, max, _) = self.zoom_range(context.content).unwrap();
                if zoom < 0 {
                    if self.pitch > old_floor {
                        (self.pitch * 2.0_f32.powf(-0.5)).max(old_floor)
                    } else {
                        old_floor / 2.0_f32.powf(0.25)
                    }
                } else if self.pitch < old_floor {
                    old_floor
                } else {
                    (self.pitch * std::f32::consts::SQRT_2).min(max)
                }
            };
        }
        if self.framing == Framing::Follow
            && let Some(p) = self.projection(context)
        {
            self.center = p.center_point();
        }
        let mut pan = Vec2::ZERO;
        for axis in 0..2 {
            let a = 4 + axis * 2;
            if keys.down[a] && keys.down[a + 1] {
                self.pan_time[axis * 2] = 0.0;
                self.pan_time[axis * 2 + 1] = 0.0;
                continue;
            }
            for side in 0..2 {
                let i = a + side;
                let t = &mut self.pan_time[axis * 2 + side];
                if !keys.down[i] || self.blocked[i] {
                    *t = 0.0;
                    continue;
                }
                let amount = if fresh[i] {
                    *t = 0.0;
                    1.0
                } else {
                    let old = (*t - 0.30).max(0.0);
                    *t += context.seconds;
                    ((*t - 0.30).max(0.0) - old) * 12.0
                };
                pan[axis] += amount * if side == 0 { -1.0 } else { 1.0 };
            }
        }
        if pan != Vec2::ZERO {
            self.framing = Framing::Inspect;
            self.center = self.center.shifted(pan);
        }
        if let Some(p) = self.projection(context) {
            self.center = p.center_point();
            self.pitch = p.pitch;
        }
        normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context() -> Context {
        let scene = Some(MapScene::Level {
            revision: 1,
            index: 0,
            bounds: [[0, 0], [83, 59]],
        });
        Context {
            scene,
            allowed: true,
            seconds: 0.1,
            content: layout(Vec2::new(960.0, 640.0), scene),
            player: MapPoint::new([40, 30], Vec2::new(0.5, 0.0)),
        }
    }
    fn ready() -> MapState {
        let mut s = MapState::default();
        s.advance(Keys::default(), context(), 3);
        s
    }
    fn press(i: usize) -> Keys {
        let mut k = Keys::default();
        k.down[i] = true;
        k.fresh[i] = true;
        k
    }
    #[test]
    fn entry_hold_release_conflict_and_stall() {
        let mut s = ready();
        s.advance(press(0), context(), 3);
        assert!(!s.active);
        let mut k = press(0);
        k.fresh = [false; 9];
        for _ in 0..11 {
            s.advance(k, context(), 3);
        }
        assert!(s.active);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(1), context(), 3);
        let mut c = context();
        c.seconds = 0.3;
        s.advance(press(1), c, 3);
        for _ in 0..20 {
            s.advance(press(1), context(), 3);
        }
        assert!(s.active);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(1), context(), 3);
        let mut k = press(1);
        k.fresh = [false; 9];
        for _ in 0..11 {
            s.advance(k, context(), 3);
        }
        assert!(!s.active);
    }
    #[test]
    fn zoom_follow_toggle_pan_resize_and_automatic_scene_reset() {
        let mut s = ready();
        s.active = true;
        let fit = s.projection(context()).unwrap();
        assert!(fit.pitch < 16.0);
        assert_eq!(s.framing, Framing::Follow);
        assert_eq!(s.projection(context()).unwrap().pitch, fit.pitch);
        s.advance(press(3), context(), 3);
        assert_eq!(s.framing, Framing::Follow);
        let followed = s.projection(context()).unwrap();
        s.advance(press(8), context(), 3);
        assert_eq!(s.framing, Framing::Inspect);
        assert_eq!(s.projection(context()).unwrap(), followed);
        s.advance(press(5), context(), 3);
        assert_eq!(s.framing, Framing::Inspect);
        let pitch = s.pitch;
        let mut c = context();
        c.content = layout(Vec2::new(440.0, 320.0), c.scene);
        assert_eq!(s.projection(c).unwrap().pitch, pitch);
        c.scene = Some(MapScene::Level {
            revision: 2,
            index: 0,
            bounds: [[0, 0], [83, 59]],
        });
        s.reconcile(c.scene, c.player);
        assert!(s.active);
        assert_eq!(s.framing, Framing::Follow);
        assert!(s.projection(c).unwrap().pitch < pitch);
        s.reconcile(None, c.player);
        assert!(!s.active);
    }

    #[test]
    fn cancellation_requires_release_and_projection_is_finite() {
        let mut s = ready();
        let mut c = context();
        c.allowed = false;
        s.advance(press(0), c, 3);
        for _ in 0..20 {
            s.advance(press(0), context(), 3);
        }
        assert!(!s.active);
        s.active = true;
        c = context();
        c.content = Rect::from_corners(Vec2::ZERO, Vec2::ZERO);
        assert!(s.projection(c).is_none());
    }
    #[test]
    fn final_size_step_can_arm_entry_but_early_release_conflicts_and_modifiers_cancel() {
        let mut s = ready();
        assert_eq!(s.advance(press(0), context(), 2), 3);
        assert_eq!(s.hold, Hold::Enter(0.0));
        s.advance(Keys::default(), context(), 3);
        assert_eq!(s.hold, Hold::Ready);
        let mut both = press(0);
        both.down[1] = true;
        both.fresh[1] = true;
        assert_eq!(s.advance(both, context(), 2), 2);
        assert_eq!(s.hold, Hold::Release);
        for _ in 0..15 {
            s.advance(press(0), context(), 3);
        }
        assert!(!s.active);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(0), context(), 3);
        let mut c = context();
        c.allowed = false;
        s.advance(press(0), c, 3);
        for _ in 0..15 {
            s.advance(press(0), context(), 3);
        }
        assert!(!s.active);
        c = context();
        c.content = layout(Vec2::ZERO, c.scene);
        s.active = true;
        assert!(s.projection(c).is_none());
    }
    #[test]
    fn pan_repeat_and_opposites_remain_deterministic_after_toggle() {
        let mut s = ready();
        s.active = true;
        for _ in 0..4 {
            s.advance(press(3), context(), 3);
        }
        s.advance(press(8), context(), 3);
        s.advance(press(5), context(), 3);
        let center = s.center;
        let mut held = press(5);
        held.fresh = [false; 9];
        for _ in 0..3 {
            s.advance(held, context(), 3);
        }
        assert_eq!(s.center, center);
        s.advance(held, context(), 3);
        assert!((s.center.relative(center.cell).x - center.fraction.x - 1.2).abs() < 0.001);
        let prior = s.projection(context()).unwrap();
        let mut zoom = press(3);
        zoom.down[2] = true;
        zoom.fresh[2] = true;
        s.advance(zoom, context(), 3);
        assert_eq!(s.projection(context()).unwrap(), prior);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(8), context(), 3);
        let center = s.center;
        let mut both = press(4);
        both.down[5] = true;
        both.fresh[5] = true;
        s.advance(both, context(), 3);
        assert_eq!(s.framing, Framing::Follow);
        assert_eq!(s.center, center);
    }
    fn journey(player: MapPoint) -> Context {
        Context {
            scene: Some(MapScene::Journey { revision: 7 }),
            player,
            ..context()
        }
    }
    fn enter_fullmap(c: Context) -> MapState {
        let mut s = MapState::default();
        s.advance(Keys::default(), c, 3);
        s.advance(press(0), c, 3);
        let mut held = press(0);
        held.fresh = [false; 9];
        for _ in 0..11 {
            s.advance(held, c, 3);
        }
        s.advance(Keys::default(), c, 3);
        assert!(s.active);
        s
    }
    fn inspect_intent(scene: Option<MapScene>, p: Projection) -> Option<InspectIntent> {
        Some(InspectIntent {
            scene: scene.unwrap(),
            center: p.center_point(),
            pitch: p.pitch,
        })
    }

    #[test]
    fn inspect_intent_freezes_the_clicked_projection_without_toggling_or_resetting() {
        for mut c in [
            context(),
            journey(MapPoint::new([1_i64 << 55, -42], Vec2::splat(0.5))),
        ] {
            let mut s = enter_fullmap(c);
            // Save a public, non-default zoom before the next update's player point.
            for _ in 0..3 {
                s.advance(press(3), c, 3);
            }
            let clicked = s.projection(c).unwrap();
            let inspect = inspect_intent(c.scene, clicked);
            c.player = c.player.shifted(Vec2::new(5.5, -3.5));
            let followed = s.projection(c).unwrap();
            assert_ne!(followed, clicked);
            assert_eq!(s.advance_with_inspect(Keys::default(), c, 3, inspect), 3);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), clicked);

            // Same-update keyboard navigation still works; later clicks don't reset it.
            s.advance_with_inspect(press(5), c, 3, inspect);
            s.advance_with_inspect(press(3), c, 3, inspect);
            let navigated = s.projection(c).unwrap();
            assert_ne!(navigated.center_point(), clicked.center_point());
            assert!(navigated.pitch > clicked.pitch);
            s.advance_with_inspect(Keys::default(), c, 3, inspect);
            assert_eq!(s.projection(c).unwrap(), navigated);

            // Fresh Backslash wins in either direction, at the ordinary keyboard projection.
            s.advance_with_inspect(press(8), c, 3, inspect);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(Keys::default(), c, 3);
            let current = s.projection(c).unwrap();
            s.advance_with_inspect(press(8), c, 3, inspect);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), current);

            s.advance(Keys::default(), c, 3);
            s.advance(press(8), c, 3);
            s.advance_with_inspect(press(5), c, 3, inspect);
            let panned = s.projection(c).unwrap();
            assert_eq!(
                panned.center_point(),
                clicked.center_point().shifted(Vec2::X)
            );
            assert_eq!(panned.pitch, clicked.pitch);
        }
    }

    #[test]
    fn inspect_intent_requires_current_scene_allowed_frame_and_valid_projection() {
        let c = context();
        let original = enter_fullmap(c);
        let p = original.projection(c).unwrap();
        let inspect = inspect_intent(c.scene, p);
        let retry = Some(MapScene::Level {
            revision: 2,
            index: 0,
            bounds: [[0, 0], [83, 59]],
        });
        for blocked in [
            Context {
                allowed: false,
                ..c
            },
            Context { seconds: 0.3, ..c },
            Context {
                seconds: f32::NAN,
                ..c
            },
            Context { scene: retry, ..c },
            Context { scene: None, ..c },
            Context {
                content: Rect::default(),
                ..c
            },
        ] {
            let mut s = enter_fullmap(c);
            s.advance_with_inspect(Keys::default(), blocked, 3, inspect);
            assert_eq!(s.framing, Framing::Follow);
        }
        let mut s = enter_fullmap(c);
        s.advance_with_inspect(Keys::default(), c, 3, inspect_intent(retry, p));
        assert_eq!(s.framing, Framing::Follow);
    }

    #[test]
    fn inspect_intent_requires_fullmap_active_before_and_after_hold_completion() {
        let c = context();
        let mut s = enter_fullmap(c);
        let inspect = inspect_intent(c.scene, s.projection(c).unwrap());
        for (key, hold) in [(1, Hold::Exit(0.95)), (0, Hold::Enter(0.95))] {
            s.hold = hold;
            let mut held = press(key);
            held.fresh = [false; 9];
            s.advance_with_inspect(held, c, 3, inspect);
            assert_eq!(s.active, key == 0);
            assert_eq!(s.framing, Framing::Follow);
        }
    }

    #[test]
    fn journey_free_pan_toggle_follow_freeze_and_reentry_keep_local_precision() {
        for cell in [
            [(1_i64 << 58) + 17, -(1_i64 << 59) + 7],
            [i64::MAX, i64::MIN],
        ] {
            let player = MapPoint::new(cell, Vec2::splat(0.5));
            let mut c = journey(player);
            let mut s = enter_fullmap(c);
            let initial = s.projection(c).unwrap();
            assert_eq!(initial.center_point(), player);
            assert!(initial.dimensions.is_none());
            assert_eq!(initial.pitch, 16.0);
            for key in [4, 5, 6, 7] {
                s.advance(press(key), c, 3);
                let mut held = press(key);
                held.fresh = [false; 9];
                for _ in 0..100 {
                    s.advance(held, c, 3);
                }
                assert_eq!(s.framing, Framing::Inspect);
                assert_ne!(s.projection(c).unwrap().center_point(), player);
                s.advance(press(8), c, 3);
                assert_eq!(s.projection(c).unwrap(), initial);
                s.advance(Keys::default(), c, 3);
                s.advance(press(8), c, 3);
                s.advance(Keys::default(), c, 3);
                assert_eq!(s.framing, Framing::Inspect);
                assert_eq!(s.projection(c).unwrap(), initial);
            }
            s.advance(press(5), c, 3);
            assert_eq!(
                s.projection(c).unwrap().center_point(),
                player.shifted(Vec2::X)
            );
            c.player = player.shifted(Vec2::new(3.0, -2.0));
            s.advance(press(8), c, 3);
            assert_eq!(s.projection(c).unwrap().center_point(), c.player);
            s.advance(press(3), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            let frozen = s.projection(c).unwrap();
            s.advance(press(8), c, 3);
            assert_eq!(s.projection(c).unwrap(), frozen);
            assert_eq!(s.framing, Framing::Inspect);
            c.player = c.player.shifted(Vec2::new(4.0, 5.0));
            assert_eq!(s.projection(c).unwrap(), frozen);
            s.advance(Keys::default(), c, 3);
            s.advance(press(1), c, 3);
            let mut held = press(1);
            held.fresh = [false; 9];
            for _ in 0..11 {
                s.advance(held, c, 3);
            }
            assert!(!s.active);
            s.advance(Keys::default(), c, 3);
            s.advance(press(0), c, 3);
            held = press(0);
            held.fresh = [false; 9];
            for _ in 0..11 {
                s.advance(held, c, 3);
            }
            assert_eq!(s.projection(c).unwrap().center_point(), c.player);
            assert_eq!(s.projection(c).unwrap().pitch, 16.0);
            s.reconcile(None, c.player);
            assert!(!s.active);
        }
    }

    #[test]
    fn palette_zoom_ladder_is_reversible_and_resize_only_changes_coverage() {
        let mut c = context();
        c.scene = Some(MapScene::Palette { revision: 5 });
        c.content = layout(Vec2::new(640.0, 480.0), c.scene);
        let mut map = enter_fullmap(c);
        assert_eq!(map.projection(c).unwrap().pitch, PALETTE_DEFAULT_PITCH);
        for _ in 0..3 {
            map.advance(press(2), c, 3);
        }
        for direction in [3, 2] {
            for i in 0..PALETTE_ZOOM.len() {
                let index = if direction == 3 {
                    i
                } else {
                    PALETTE_ZOOM.len() - 1 - i
                };
                let expected = PALETTE_ZOOM[index];
                let small = map.projection(c).unwrap();
                let mut big = c;
                big.content = layout(Vec2::new(3840.0, 2160.0), c.scene);
                let big = map.projection(big).unwrap();
                assert_eq!((small.pitch, big.pitch), (expected, expected));
                assert_eq!(small.center_point(), big.center_point());
                assert!(small.sample_count() < big.sample_count());
                map.advance(press(direction), c, 3);
            }
        }
        assert_eq!(map.projection(c).unwrap().pitch, GRID_MIN_PITCH);
    }

    #[test]
    fn journey_nominal_and_sampled_coverage_stay_bounded_at_all_window_scales() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(639.0, 640.0),
            Vec2::new(640.0, 640.0),
            Vec2::new(641.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1280.0, 900.0),
            Vec2::new(20000.0, 14000.0),
            Vec2::new(14000.0, 20000.0),
        ] {
            for fraction in [Vec2::ZERO, Vec2::splat(0.5), Vec2::new(0.375, 0.625)] {
                let mut c = journey(MapPoint::new([-(1_i64 << 58), 1_i64 << 60], fraction));
                c.content = layout(size, c.scene);
                let mut s = enter_fullmap(c);
                for _ in 0..40 {
                    s.advance(press(2), c, 3);
                }
                let p = s.projection(c).unwrap();
                let span = p.content.size() / p.pitch;
                assert!(
                    span.x <= 84.0 * 2.0_f32.powf(0.25) + 0.0001
                        && span.y <= 60.0 * 2.0_f32.powf(0.25) + 0.0001
                );
                let [a, b] = p.visible();
                assert!(
                    b[0] - a[0] < JOURNEY_SAMPLE_COLUMNS as i64
                        && b[1] - a[1] < JOURNEY_SAMPLE_ROWS as i64
                );
                assert!(p.sample_count() <= JOURNEY_SAMPLE_COLUMNS * JOURNEY_SAMPLE_ROWS);
                assert!(b[0] - a[0] < 104 && b[1] - a[1] < 76);
                assert_eq!(p.center_point(), c.player);
                if size.x > 10000.0 {
                    assert!(p.pitch > 80.0);
                }
            }
        }
    }
    #[test]
    fn journey_entry_anchor_uses_public_point_at_hold_completion_not_at_arming() {
        let mut c = journey(MapPoint::new([100, 200], Vec2::ZERO));
        let mut s = MapState::default();
        s.advance(Keys::default(), c, 3);
        s.advance(press(0), c, 3);
        c.player = c.player.shifted(Vec2::new(5.5, -3.5));
        let mut held = press(0);
        held.fresh = [false; 9];
        for _ in 0..11 {
            s.advance(held, c, 3);
        }
        assert_eq!(s.projection(c).unwrap().center_point(), c.player);
    }
    #[test]
    fn footer_width_threshold_keeps_navigation_return_and_reserved_map_space() {
        for width in [440.0, 639.0, 640.0, 641.0, 960.0, 1280.0] {
            let size = Vec2::new(width, 640.0);
            let footer = footer_layout(size);
            let wide = width >= 640.0;
            let bottom = -size.y * 0.5;
            assert_eq!(footer.navigation.y - bottom, if wide { 20.0 } else { 44.0 });
            assert_eq!(footer.exit, Vec2::new(size.x * 0.5 - 20.0, bottom + 20.0));
            let old_reservation = if wide { 65.0 } else { 94.0 };
            assert_eq!(footer.reserved_height, if wide { 34.0 } else { 58.0 });
            let old_map_height =
                size.y - crate::scene::header_height(size) - 20.0 - old_reservation;
            assert_eq!(
                layout(size, context().scene).height(),
                old_map_height + if wide { 31.0 } else { 36.0 }
            );
            assert_eq!(
                44.0 - (footer.navigation.y - bottom),
                if wide { 24.0 } else { 0.0 }
            );
        }
    }
    #[test]
    fn toggle_follow_preserves_pitch_freezes_display_and_requires_fresh_release() {
        for mut c in [
            context(),
            journey(MapPoint::new(
                [1_i64 << 59, -(1_i64 << 58)],
                Vec2::splat(0.5),
            )),
        ] {
            let mut s = MapState::default();
            s.advance(Keys::default(), c, 3);
            s.active = true;
            let pitch = s.projection(c).unwrap().pitch;
            assert_eq!(s.framing, Framing::Follow);
            assert_eq!(s.follow_hint(), "\\ unfollow");
            s.framing = Framing::Inspect;
            assert!(s.follow_hint() == "\\ follow");
            s.advance(press(8), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            assert_eq!(s.projection(c).unwrap().pitch, pitch);
            assert!(s.follow_hint() == "\\ unfollow");
            assert!(s.follow_hint().is_ascii());
            for _ in 0..4 {
                s.advance(press(8), c, 3);
            }
            assert_eq!(s.framing, Framing::Follow); // Repeated edge noise while held is latched.
            s.advance(Keys::default(), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            let followed = s.projection(c).unwrap();
            s.advance(press(8), c, 3);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), followed);
            c.player = c.player.shifted(Vec2::new(10.5, -3.5));
            assert_eq!(s.projection(c).unwrap(), followed);
            s.advance(Keys::default(), c, 3);
            s.advance(press(8), c, 3);
            assert_eq!(s.projection(c).unwrap().pitch, pitch);
            s.advance(press(3), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            assert!(s.projection(c).unwrap().pitch >= pitch);
            for stalled in [false, true] {
                s.advance(Keys::default(), c, 3);
                let mut blocked = c;
                if stalled {
                    blocked.seconds = 0.3;
                } else {
                    blocked.allowed = false;
                }
                let prior = s.framing;
                s.advance(press(8), blocked, 3);
                s.advance(press(8), c, 3);
                assert_eq!(s.framing, prior);
                s.advance(Keys::default(), c, 3);
                s.advance(press(8), c, 3);
                assert_ne!(s.framing, prior);
            }
            c.scene = c.scene.map(|scene| match scene {
                MapScene::Level {
                    revision,
                    index,
                    bounds,
                } => MapScene::Level {
                    revision: revision + 1,
                    index,
                    bounds,
                },
                MapScene::Journey { revision } => MapScene::Journey {
                    revision: revision + 1,
                },
                MapScene::Palette { revision } => MapScene::Palette {
                    revision: revision + 1,
                },
            });
            s.advance(press(8), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(press(8), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(Keys::default(), c, 3);
            s.advance(press(8), c, 3);
            assert_eq!(s.framing, Framing::Inspect);
        }
    }
    #[test]
    fn finite_follow_toggle_clamps_player_at_current_zoom_without_zoom_jump() {
        let mut c = context();
        let mut s = ready();
        s.active = true;
        s.framing = Framing::Inspect;
        for _ in 0..4 {
            s.advance(press(3), c, 3);
        }
        let before = s.projection(c).unwrap();
        c.player = MapPoint::new([83, 59], Vec2::splat(0.5));
        s.advance(press(8), c, 3);
        let p = s.projection(c).unwrap();
        assert_eq!(p.pitch, before.pitch);
        assert!(p.center.x < 83.0 && p.center.y < 59.0);
        s.advance(Keys::default(), c, 3);
        s.advance(press(8), c, 3);
        assert_eq!(s.projection(c).unwrap(), p);
    }
    #[test]
    fn zoom_ladder_retains_old_stop_and_caps_at_quarter_power_floor_in_both_directions() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(639.0, 640.0),
            Vec2::new(640.0, 640.0),
            Vec2::new(641.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1280.0, 900.0),
            Vec2::new(20000.0, 14000.0),
        ] {
            for frame in [Framing::Overview, Framing::Follow, Framing::Inspect] {
                for scene in [
                    context().scene,
                    Some(MapScene::Level {
                        revision: 2,
                        index: 1,
                        bounds: [
                            [1_i64 << 58, -(1_i64 << 59)],
                            [(1_i64 << 58) + 59, -(1_i64 << 59) + 83],
                        ],
                    }),
                    Some(MapScene::Journey { revision: 3 }),
                ] {
                    let mut c = context();
                    c.scene = scene;
                    c.content = layout(size, scene);
                    if matches!(scene, Some(MapScene::Journey { .. })) {
                        c.player =
                            MapPoint::new([-(1_i64 << 59), 1_i64 << 58], Vec2::new(0.375, 0.625));
                    } else if let Some(MapScene::Level { bounds, .. }) = scene {
                        c.player = MapPoint::new(offset(bounds[0], [10, 15]), Vec2::splat(0.5));
                    }
                    let mut s = MapState::default();
                    s.advance(Keys::default(), c, 3);
                    s.active = true;
                    s.framing = frame;
                    let (old_floor, max, default) = s.zoom_range(c.content).unwrap();
                    if let Some(d) = s.dimensions() {
                        assert_eq!(old_floor, (c.content.size() / d).min_element().min(80.0));
                        assert_eq!((default, max), (old_floor, 80.0));
                    } else {
                        let raw = (c.content.size() / Vec2::new(84.0, 60.0)).max_element();
                        assert!(old_floor == raw || old_floor == raw.next_up());
                        assert_eq!(
                            (default, max),
                            (16.0_f32.max(old_floor), 80.0_f32.max(old_floor))
                        );
                    }
                    assert_eq!(s.projection(c).unwrap().pitch, default);
                    for _ in 0..40 {
                        s.advance(press(3), c, 3);
                    }
                    assert_eq!(s.projection(c).unwrap().pitch, max);
                    let mut expected = max;
                    for _ in 0..40 {
                        if expected == old_floor {
                            break;
                        }
                        expected = (expected * 2.0_f32.powf(-0.5)).clamp(old_floor, max);
                        s.advance(press(2), c, 3);
                        assert_eq!(s.projection(c).unwrap().pitch, expected);
                    }
                    assert_eq!(expected, old_floor);
                    let at_old = s.projection(c).unwrap();
                    s.advance(press(2), c, 3);
                    let extra = s.projection(c).unwrap();
                    assert_eq!(extra.pitch, old_floor / 2.0_f32.powf(0.25));
                    assert!(extra.pitch > old_floor / std::f32::consts::SQRT_2);
                    for _ in 0..3 {
                        s.advance(press(2), c, 3);
                        assert_eq!(s.projection(c).unwrap(), extra);
                    }
                    if let Some(d) = extra.dimensions {
                        assert!(
                            extra
                                .project(Vec2::splat(-0.5))
                                .cmpgt(extra.content.min)
                                .all()
                        );
                        assert!(
                            extra
                                .project(d - Vec2::splat(0.5))
                                .cmplt(extra.content.max)
                                .all()
                        );
                        let [low, high] = extra.visible();
                        assert!(
                            low[0] >= -1
                                && low[1] >= -1
                                && high[0] <= d.x as i64
                                && high[1] <= d.y as i64
                        );
                    } else {
                        assert_eq!(extra.center_point(), c.player);
                        let old_span = at_old.content.size() / at_old.pitch;
                        assert!(old_span.x <= 84.0 && old_span.y <= 60.0);
                        assert!(at_old.sample_count() <= 88 * 64);
                    }
                    s.advance(press(3), c, 3);
                    assert_eq!(s.projection(c).unwrap(), at_old);
                    s.advance(press(2), c, 3);
                    s.advance(press(2), c, 3);
                    s.advance(Keys::default(), c, 3);
                    s.advance(press(8), c, 3);
                    assert_eq!(s.projection(c).unwrap().pitch, extra.pitch);
                }
            }
        }
    }
    #[test]
    fn resize_snaps_between_retained_stops_and_clamps_below_floor_including_removed_pitch() {
        assert_eq!(Framing::default(), Framing::Follow);
        assert_eq!(MapState::default().framing, Framing::Follow);
        for original in [
            context(),
            journey(MapPoint::new(
                [-(1_i64 << 59), 1_i64 << 58],
                Vec2::splat(0.5),
            )),
        ] {
            let mut initial = MapState::default();
            initial.reconcile(original.scene, original.player);
            let start = initial.zoom_range(original.content).unwrap().0 / 2.0_f32.powf(0.25);
            for (size, upper_interval) in if initial.dimensions().is_some() {
                [
                    (Vec2::new(960.0, 576.0), true),
                    (Vec2::new(960.0, 704.0), false),
                ]
            } else {
                [
                    (Vec2::new(880.0, 640.0), true),
                    (Vec2::new(1040.0, 640.0), false),
                ]
            } {
                let mut resized = original;
                resized.content = layout(size, resized.scene);
                let old = initial.zoom_range(resized.content).unwrap().0;
                let floor = old / 2.0_f32.powf(0.25);
                let removed_floor = old / std::f32::consts::SQRT_2;
                assert!(if upper_interval {
                    floor < start && start < old
                } else {
                    removed_floor < start && start < floor
                });
                for framing in [Framing::Follow, Framing::Inspect] {
                    let mut legacy = MapState::default();
                    legacy.reconcile(resized.scene, resized.player);
                    legacy.active = true;
                    legacy.framing = framing;
                    legacy.advance(Keys::default(), resized, 3);
                    legacy.pitch = removed_floor;
                    assert_eq!(legacy.projection(resized).unwrap().pitch, floor);
                    legacy.advance(press(2), resized, 3);
                    assert_eq!(legacy.projection(resized).unwrap().pitch, floor);
                    legacy.advance(press(3), resized, 3);
                    assert_eq!(legacy.projection(resized).unwrap().pitch, old);
                    for (key, expected) in [(2, floor), (3, old)] {
                        let mut s = MapState::default();
                        s.advance(Keys::default(), original, 3);
                        s.active = true;
                        s.framing = framing;
                        s.pitch = start;
                        assert_eq!(s.projection(resized).unwrap().pitch, start.max(floor));
                        s.advance(press(key), resized, 3);
                        assert_eq!(s.projection(resized).unwrap().pitch, expected);
                        assert_eq!(s.framing, framing);
                    }
                }
            }
        }
    }
}
