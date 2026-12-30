//! Presentation-only navigation, with exact integer origins for unbounded worlds.
#[cfg(any(target_arch = "wasm32", test))]
use crate::web_view::MOBILE_ZOOM_FACTORS;
use crate::{
    motion::{CELL, Pose},
    world::{Cell, offset},
};
use bevy::prelude::*;

#[cfg(any(target_arch = "wasm32", test))]
const MOBILE_ENTRY_STOP: usize = 3; // 80 / 5 keeps the existing 16 px Fullmap entry pitch.

// Bound procedural terrain sampling even on very large Journey viewports.
const JOURNEY_MAX_SPAN: Vec2 = Vec2::new(226.0, 150.0);
// Floor/ceil plus two neighboring cells require up to five extra samples.
const JOURNEY_SAMPLE_COLUMNS: usize = JOURNEY_MAX_SPAN.x as usize + 5;
const JOURNEY_SAMPLE_ROWS: usize = JOURNEY_MAX_SPAN.y as usize + 5;

pub const GRID_MIN_PITCH: f32 = 9.0;
const DEFAULT_PITCH: f32 = 16.0;
// (Cell pitch, ruler interval), widest to closest.
const ZOOM: [(f32, i64); 5] = [
    (4.0, 10),
    (GRID_MIN_PITCH, 5),
    (DEFAULT_PITCH, 3),
    (24.0, 2),
    (80.0, 1),
];

fn zoom_scale(content: Rect, scene: Option<MapScene>) -> f32 {
    if matches!(scene, Some(MapScene::Journey { .. })) {
        (content.size() / (JOURNEY_MAX_SPAN * ZOOM[0].0))
            .max_element()
            .max(1.0)
    } else {
        1.0
    }
}

pub fn ruler_stride(p: Projection, scene: Option<MapScene>) -> i64 {
    if matches!(scene, Some(MapScene::Canvas { .. })) && p.pitch < ZOOM[0].0 {
        return 20; // Keep ruler labels separated at the mobile 30× stop.
    }
    stride_at_pitch(p.pitch, zoom_scale(p.content, scene))
}

fn stride_at_pitch(pitch: f32, scale: f32) -> i64 {
    // Keep labels at least 40 logical pixels apart where possible, using only
    // the five intervals. An exceptionally small finite level fit can use 10
    // even below the normal widest pitch.
    ZOOM.iter()
        .rev()
        .find_map(|&(_, stride)| (pitch >= (40.0 / stride as f32) * scale).then_some(stride))
        .unwrap_or(ZOOM[0].1)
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
    Canvas {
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
    // Plus, minus, Escape, left, right, down, up, toggle follow.
    pub down: [bool; 8],
    pub fresh: [bool; 8],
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

impl Context {
    pub(crate) fn with_mobile_footer(mut self, size: Vec2) -> Self {
        self.content.min.y = self.content.min.y.max(-size.y * 0.5 + 64.0);
        self
    }
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Default)]
pub(crate) struct MobileMapInput {
    pub open: Option<bool>,
    pub pan: Vec2,
    pub zoom: i8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Hold {
    #[default]
    Ready,
    Enter(f32),
    Hide(f32),
    Release,
}
/// A temporary drawing supplies its own mode badge and controls, without changing navigation.
#[derive(Resource)]
pub(crate) struct SheetOverlay {
    pub label: &'static str,
}

#[derive(Resource, Default, Debug)]
pub struct MapState {
    pub active: bool,
    pub just_closed: bool,
    pub framing: Framing,
    // Journey pitch is stored before viewport scaling so resize keeps the zoom stop.
    pitch: f32,
    #[cfg(any(target_arch = "wasm32", test))]
    mobile_zoom_stop: Option<usize>,
    center: MapPoint,
    anchor: MapPoint,
    scene: Option<MapScene>,
    hold: Hold,
    blocked: [bool; 8],
    pan_time: [f32; 4],
    canvas_center: Option<MapPoint>,
    canvas_zoom_out: usize,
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
    #[cfg(feature = "doom")]
    pub(crate) fn at_widest_canvas_zoom(self) -> bool {
        // Canvas pitches are unscaled. Match the stop itself, not a rounded ruler interval.
        self.pitch == ZOOM[0].0
    }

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
    pub pan: Vec2,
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
        pan: navigation + Vec2::X * 162.0,
        follow: navigation + Vec2::X * 214.0,
        exit: Vec2::new(size.x * 0.5 - 20.0, bottom + 20.0),
        reserved_height: if wide { 34.0 } else { 58.0 },
    }
}

/// Top grid edge, below the Canvas title and the horizontal coordinate ruler.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn canvas_fullmap_grid_top(width: f32, height: f32) -> f32 {
    40.0 * crate::scene::ui_scale(Vec2::new(width, height)) + 24.0
}

/// Reserve the scene's header and footer even when Tab hides the overlays.
pub fn layout(size: Vec2, scene: Option<MapScene>) -> Rect {
    let top_inset = if matches!(scene, Some(MapScene::Canvas { .. })) {
        canvas_fullmap_grid_top(size.x, size.y)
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
// All rendering, including HUD placement and ink culling, uses the same
// viewport even when motion rebases the world around Vimmy.
pub(crate) fn display_pose(map: Option<&MapState>, mut pose: Pose) -> Pose {
    if let Some(center) = map.filter(|m| !m.active).and_then(|m| m.canvas_center) {
        pose.camera = center.relative(pose.origin) * CELL;
    }
    pose
}

impl MapState {
    fn canvas_stop(&self) -> (f32, i64) {
        ZOOM[ZOOM.len() - 1 - self.canvas_zoom_out]
    }

    pub(crate) fn canvas_parked(&self) -> bool {
        !self.active && self.canvas_center.is_some()
    }

    pub(crate) fn canvas_scale(&self) -> f32 {
        if self.active {
            1.0
        } else {
            CELL / self.canvas_stop().0
        }
    }

    // Run after advance to share its focus and mode-transition release latches.
    pub(crate) fn navigate_canvas(
        &mut self,
        keys: Keys,
        seconds: f32,
        pose: Pose,
        zoom_out: i8,
    ) -> Option<Vec2> {
        if self.active || !matches!(self.scene, Some(MapScene::Canvas { .. })) {
            return None;
        }
        self.canvas_zoom_out = self
            .canvas_zoom_out
            .saturating_add_signed(zoom_out as isize)
            .min(ZOOM.len() - 1);
        let followed = || MapPoint::new(pose.origin, pose.camera / CELL);
        let pan = self.pan(keys, seconds);
        if keys.fresh[7] && !self.blocked[7] {
            self.blocked[7] = true;
            if pan == Vec2::ZERO {
                if let Some(center) = self.canvas_center.take() {
                    return Some(center.relative(pose.origin) * CELL);
                }
                self.canvas_center = Some(followed());
            }
        }
        if pan != Vec2::ZERO {
            self.canvas_center = Some(
                self.canvas_center
                    .unwrap_or_else(followed)
                    .shifted(pan * self.canvas_stop().1 as f32),
            );
        }
        None
    }

    fn pan(&mut self, keys: Keys, seconds: f32) -> Vec2 {
        let mut pan = Vec2::ZERO;
        for axis in 0..2 {
            let a = 3 + axis * 2;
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
                let amount = if keys.fresh[i] {
                    *t = 0.0;
                    1.0
                } else {
                    let old = (*t - 0.30).max(0.0);
                    *t += seconds;
                    ((*t - 0.30).max(0.0) - old) * 12.0
                };
                pan[axis] += amount * if side == 0 { -1.0 } else { 1.0 };
            }
        }
        pan
    }

    fn reset(&mut self) {
        self.framing = Framing::Follow;
        self.pitch = 0.0;
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.mobile_zoom_stop = None;
        }
        self.center = self.anchor;
    }
    pub fn reconcile(&mut self, scene: Option<MapScene>, player: MapPoint) {
        if self.scene != scene {
            self.scene = scene;
            self.canvas_center = None;
            self.canvas_zoom_out = 0;
            if scene.is_none() {
                self.active = false;
            }
            self.anchor = player;
            self.reset();
            self.hold = Hold::Release;
            self.blocked = [true; 8];
            self.pan_time = [0.0; 4];
        }
    }
    fn open_following(&mut self, player: MapPoint) {
        self.active = true;
        self.pan_time = [0.0; 4];
        self.anchor = player;
        // Recenter without discarding the scene's zoom.
        self.framing = Framing::Follow;
        self.center = player;
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn advance_mobile(&mut self, context: Context, input: MobileMapInput) {
        self.just_closed = false;
        self.reconcile(context.scene, context.player);
        if !matches!(context.scene, Some(MapScene::Canvas { .. })) {
            return;
        }
        if input.open == Some(!self.active) {
            if self.active {
                self.active = false;
                self.just_closed = true;
            } else {
                self.open_following(context.player);
            }
        }
        if self.active {
            self.mobile_zoom_stop.get_or_insert(MOBILE_ENTRY_STOP);
        }
        let Some(p) = self.projection(context) else {
            return;
        };
        self.center = p.center_point();
        if let Some(stop) = &mut self.mobile_zoom_stop {
            *stop = stop
                .saturating_add_signed(-isize::from(input.zoom))
                .min(MOBILE_ZOOM_FACTORS.len() - 1);
        }
        if input.pan != Vec2::ZERO {
            // Drag in logical screen pixels, independent of the ruler interval.
            let pitch = self.projection(context).unwrap().pitch;
            self.framing = Framing::Inspect;
            self.center = self.center.shifted(input.pan / pitch);
        }
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn mobile_zoom_availability(&self, context: Context) -> (bool, bool) {
        self.mobile_zoom_stop
            .filter(|_| self.projection(context).is_some())
            .map_or((false, false), |stop| {
                (stop + 1 < MOBILE_ZOOM_FACTORS.len(), stop > 0)
            })
    }

    fn step_zoom(&mut self, context: Context, inward: bool) {
        if self.framing == Framing::Overview {
            self.framing = Framing::Inspect;
        }
        // A fitted Level can start between stops. Skip any stop that would
        // repeat its current ruler interval instead of advancing the ladder.
        let stride = stride_at_pitch(self.pitch, 1.0);
        let stops = self.zoom_stops(context.content);
        self.pitch = if inward {
            stops
                .into_iter()
                .zip(ZOOM)
                .find_map(|(pitch, (_, interval))| (interval < stride).then_some(pitch))
                .unwrap_or(stops[4])
        } else {
            stops
                .into_iter()
                .zip(ZOOM)
                .rev()
                .find_map(|(pitch, (_, interval))| (interval > stride).then_some(pitch))
                .unwrap_or(stops[0])
        };
    }

    fn dimensions(&self) -> Option<Vec2> {
        match self.scene? {
            MapScene::Journey { .. } | MapScene::Canvas { .. } => None,
            MapScene::Level { bounds: b, .. } => Some(Vec2::new(
                (i128::from(b[1][0]) - i128::from(b[0][0]) + 1) as f32,
                (i128::from(b[1][1]) - i128::from(b[0][1]) + 1) as f32,
            )),
        }
    }
    fn entry_pitch(&self, content: Rect) -> f32 {
        self.dimensions().map_or(DEFAULT_PITCH, |d| {
            (content.size() / d).min_element().min(ZOOM[4].0)
        })
    }
    fn zoom_stops(&self, content: Rect) -> [f32; 5] {
        let mut stops = ZOOM.map(|(pitch, _)| pitch);
        if self.dimensions().is_some() {
            // A small window must still be able to fit the entire level with margin.
            stops[0] = stops[0].min(self.entry_pitch(content) / 2.0_f32.powf(0.25));
        }
        stops
    }
    pub fn projection(&self, context: Context) -> Option<Projection> {
        let size = context.content.size();
        if !self.active || self.scene.is_none() || !size.is_finite() || size.min_element() <= 0.0 {
            return None;
        }
        let dimensions = self.dimensions();
        let stops = self.zoom_stops(context.content);
        let pitch =
            if self.pitch == 0.0 || self.framing == Framing::Overview && dimensions.is_some() {
                self.entry_pitch(context.content)
            } else {
                self.pitch.clamp(stops[0], stops[4])
            } * zoom_scale(context.content, self.scene);
        #[cfg(any(target_arch = "wasm32", test))]
        let pitch = self
            .mobile_zoom_stop
            .map_or(pitch, |stop| CELL / f32::from(MOBILE_ZOOM_FACTORS[stop]));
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
            if matches!(self.scene, Some(MapScene::Journey { .. })) {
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
                crate::scene::hold_progress_label("hold + / full map", f64::from(t * 100.0))
            }
            _ => "hold + / full map   - / smaller".into(),
        }
    }
    pub fn normal_hint(&self, preference: i8) -> String {
        match preference {
            3 => self.entry_hint(),
            -1 => match self.hold {
                Hold::Hide(t) => {
                    crate::scene::hold_progress_label("hold - / hide map", f64::from(t * 100.0))
                }
                _ => "+ / larger   hold - / hide map".into(),
            },
            _ => "+ / larger   - / smaller".into(),
        }
    }
    pub fn follow_hint(&self) -> &'static str {
        let following = if self.active {
            self.framing == Framing::Follow
        } else {
            !self.canvas_parked()
        };
        // Reserve the prefix so only "un" toggles, not the action or its keycap.
        if following {
            "unfollow  \\"
        } else {
            "  follow  \\"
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
        self.just_closed = false;
        let was_active_in_scene = self.active && self.scene == context.scene;
        self.reconcile(context.scene, context.player);
        for i in 0..keys.down.len() {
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
        let fresh = std::array::from_fn::<_, 8, _>(|i| keys.fresh[i] && !self.blocked[i]);
        if self.active && fresh[2] {
            self.active = false;
            self.just_closed = true;
            self.blocked = keys.down;
            self.pan_time = [0.0; 4];
            self.hold = if keys.down[0] || keys.down[1] {
                Hold::Release
            } else {
                Hold::Ready
            };
            return normal;
        }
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
                    self.open_following(context.player);
                    self.blocked = keys.down;
                    Hold::Release
                } else {
                    Hold::Enter(t + context.seconds)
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
            Hold::Enter(_) | Hold::Hide(_) if !keys.down[0] && !keys.down[1] => Hold::Ready,
            Hold::Enter(_) | Hold::Hide(_) => Hold::Release,
            other => other,
        };
        if !self.active {
            return normal;
        }
        let Some(p) = self.projection(context) else {
            return normal;
        };
        self.center = p.center_point();
        let stops = self.zoom_stops(context.content);
        if self.pitch == 0.0 || self.framing == Framing::Overview && p.dimensions.is_some() {
            self.pitch = self.entry_pitch(context.content);
        } else {
            self.pitch = self.pitch.clamp(stops[0], stops[4]);
        }
        if fresh[7] {
            self.framing = if self.framing == Framing::Follow {
                Framing::Inspect
            } else {
                Framing::Follow
            };
            self.blocked[7] = true;
        } else if was_active_in_scene
            && self.framing != Framing::Inspect
            && let Some(inspect) = inspect.filter(|intent| Some(intent.scene) == self.scene)
        {
            // Follow may already have moved past the projection the player clicked.
            self.framing = Framing::Inspect;
            self.center = inspect.center;
            if inspect.pitch != p.pitch {
                self.pitch = (inspect.pitch / zoom_scale(context.content, self.scene))
                    .clamp(stops[0], stops[4]);
            }
        }
        let zoom = if was_active_in_scene && !conflict {
            i32::from(fresh[0]) - i32::from(fresh[1])
        } else {
            0
        };
        if zoom != 0 {
            self.step_zoom(context, zoom > 0);
        }
        if self.framing == Framing::Follow
            && let Some(p) = self.projection(context)
        {
            self.center = p.center_point();
        }
        let pan = self.pan(keys, context.seconds);
        if pan != Vec2::ZERO {
            // One tap pans one ruler interval. Use the new pitch if this frame also zoomed.
            let cells_per_step = stride_at_pitch(self.pitch, 1.0) as f32;
            self.framing = Framing::Inspect;
            self.center = self.center.shifted(pan * cells_per_step);
        }
        if let Some(p) = self.projection(context) {
            self.center = p.center_point();
        }
        normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mobile_fullmap_uses_canvas_zoom_factors_and_pans_in_pixels() {
        let size = Vec2::new(390.0, 844.0);
        let scene = Some(MapScene::Canvas { revision: 1 });
        let player = MapPoint::new([1_000_000_000, -70], Vec2::splat(0.5));
        let ctx = Context {
            scene,
            allowed: false, // The inert Canvas does not have keyboard focus.
            seconds: 0.0,
            content: layout(size, scene),
            player,
        }
        .with_mobile_footer(size);
        let mut map = MapState::default();
        map.advance_mobile(
            ctx,
            MobileMapInput {
                open: Some(true),
                ..default()
            },
        );
        let projection = map.projection(ctx).unwrap();
        assert_eq!(projection.pitch, 16.0);
        assert_eq!(projection.center_point(), player);
        assert_eq!(projection.content.min.y, -size.y * 0.5 + 64.0);
        map.advance_mobile(
            ctx,
            MobileMapInput {
                zoom: -2,
                pan: Vec2::new(10.0, -6.0),
                ..default()
            },
        );
        let projection = map.projection(ctx).unwrap();
        assert_eq!(projection.pitch, 4.0);
        assert_eq!(
            projection.center_point(),
            player.shifted(Vec2::new(2.5, -1.5))
        );
        assert_eq!(map.framing, Framing::Inspect);
        assert_eq!(map.mobile_zoom_availability(ctx), (true, true));
        map.advance_mobile(
            ctx,
            MobileMapInput {
                zoom: -2,
                ..default()
            },
        );
        let widest = map.projection(ctx).unwrap();
        assert_eq!(widest.pitch, CELL / 30.0);
        assert_eq!(ruler_stride(widest, scene), 20);
        assert_eq!(map.mobile_zoom_availability(ctx), (false, true));
        for factor in MOBILE_ZOOM_FACTORS.into_iter().rev().skip(1) {
            map.advance_mobile(
                ctx,
                MobileMapInput {
                    zoom: 1,
                    ..default()
                },
            );
            let projection = map.projection(ctx).unwrap();
            assert_eq!(projection.pitch, CELL / f32::from(factor));
            assert_eq!(projection.center_point(), widest.center_point());
        }
        assert_eq!(map.projection(ctx).unwrap().pitch, CELL);
        assert_eq!(map.mobile_zoom_availability(ctx), (true, false));
        map.advance_mobile(
            ctx,
            MobileMapInput {
                open: Some(false),
                ..default()
            },
        );
        assert!(map.just_closed && map.projection(ctx).is_none());
        map.advance_mobile(
            ctx,
            MobileMapInput {
                open: Some(true),
                ..default()
            },
        );
        let reopened = map.projection(ctx).unwrap();
        assert_eq!(reopened.pitch, 80.0);
        assert_eq!(reopened.center_point(), player);
    }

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
        k.fresh = [false; 8];
        for _ in 0..11 {
            s.advance(k, context(), 3);
        }
        assert!(s.active);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(1), context(), 3);
        assert!(s.active, "minus zooms out instead of closing");
        let mut c = context();
        c.seconds = 0.3;
        s.advance(press(2), c, 3);
        s.advance(press(2), context(), 3);
        assert!(
            s.active,
            "an Escape press rejected during a stall must be released"
        );
        s.advance(Keys::default(), context(), 3);
        assert_eq!(s.advance(press(2), context(), 3), 3);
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
        s.advance(press(0), context(), 3);
        assert_eq!(s.framing, Framing::Follow);
        let followed = s.projection(context()).unwrap();
        s.advance(press(7), context(), 3);
        assert_eq!(s.framing, Framing::Inspect);
        assert_eq!(s.projection(context()).unwrap(), followed);
        s.advance(press(4), context(), 3);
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
    fn arrow_taps_and_holds_pan_by_ruler_intervals_at_every_zoom() {
        for size in [Vec2::new(960.0, 640.0), Vec2::new(3840.0, 2160.0)] {
            let mut c = journey(MapPoint::new([1 << 58, -(1 << 59)], Vec2::splat(0.5)));
            c.content = layout(size, c.scene);
            c.seconds = 0.125;
            let mut s = enter_fullmap(c);
            for _ in 0..4 {
                s.advance(press(0), c, 3);
            }
            for (i, stride) in [1.0, 2.0, 3.0, 5.0, 10.0].into_iter().enumerate() {
                let before = s.projection(c).unwrap().center_point();
                let mut tap = press(4);
                if i > 0 {
                    // A simultaneous zoom-out and arrow press uses the resulting zoom stop.
                    tap.down[1] = true;
                    tap.fresh[1] = true;
                }
                s.advance(tap, c, 3);
                assert_eq!(s.framing, Framing::Inspect);
                let p = s.projection(c).unwrap();
                assert_eq!(ruler_stride(p, c.scene), stride as i64);
                let after_tap = before.shifted(Vec2::X * stride);
                assert_eq!(p.center_point(), after_tap);

                let mut held = press(4);
                held.fresh = [false; 8];
                for _ in 0..2 {
                    s.advance(held, c, 3);
                }
                assert_eq!(s.projection(c).unwrap().center_point(), after_tap);
                for _ in 0..2 {
                    s.advance(held, c, 3);
                }
                // A half-second hold pans for 0.2 s after the 0.3 s delay.
                let center = s.projection(c).unwrap().center_point();
                let expected = after_tap.fraction + Vec2::X * (0.2 * 12.0 * stride);
                assert!(center.relative(after_tap.cell).abs_diff_eq(expected, 0.001));
                s.advance(Keys::default(), c, 3);
            }
        }
    }

    #[test]
    fn pan_repeat_and_opposites_remain_deterministic_after_toggle() {
        let mut s = ready();
        s.active = true;
        for _ in 0..4 {
            s.advance(press(0), context(), 3);
        }
        s.advance(press(7), context(), 3);
        s.advance(press(4), context(), 3);
        let center = s.center;
        let mut held = press(4);
        held.fresh = [false; 8];
        for _ in 0..3 {
            s.advance(held, context(), 3);
        }
        assert_eq!(s.center, center);
        s.advance(held, context(), 3);
        assert!((s.center.relative(center.cell).x - center.fraction.x - 1.2).abs() < 0.001);
        let prior = s.projection(context()).unwrap();
        let mut zoom = press(0);
        zoom.down[1] = true;
        zoom.fresh[1] = true;
        s.advance(zoom, context(), 3);
        assert_eq!(s.projection(context()).unwrap(), prior);
        s.advance(Keys::default(), context(), 3);
        s.advance(press(7), context(), 3);
        let center = s.center;
        let mut both = press(3);
        both.down[4] = true;
        both.fresh[4] = true;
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
        held.fresh = [false; 8];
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
            s.advance(press(0), c, 3);
            let clicked = s.projection(c).unwrap();
            let inspect = inspect_intent(c.scene, clicked);
            c.player = c.player.shifted(Vec2::new(5.5, -3.5));
            let followed = s.projection(c).unwrap();
            assert_ne!(followed, clicked);
            assert_eq!(s.advance_with_inspect(Keys::default(), c, 3, inspect), 3);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), clicked);

            // Same-update keyboard navigation still works; later clicks don't reset it.
            s.advance_with_inspect(press(4), c, 3, inspect);
            s.advance_with_inspect(press(0), c, 3, inspect);
            let navigated = s.projection(c).unwrap();
            assert_ne!(navigated.center_point(), clicked.center_point());
            assert!(navigated.pitch > clicked.pitch);
            s.advance_with_inspect(Keys::default(), c, 3, inspect);
            assert_eq!(s.projection(c).unwrap(), navigated);

            // Fresh Backslash wins in either direction, at the ordinary keyboard projection.
            s.advance_with_inspect(press(7), c, 3, inspect);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(Keys::default(), c, 3);
            let current = s.projection(c).unwrap();
            s.advance_with_inspect(press(7), c, 3, inspect);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), current);

            s.advance(Keys::default(), c, 3);
            s.advance(press(7), c, 3);
            s.advance_with_inspect(press(4), c, 3, inspect);
            let panned = s.projection(c).unwrap();
            assert_eq!(
                panned.center_point(),
                clicked
                    .center_point()
                    .shifted(Vec2::X * ruler_stride(clicked, c.scene) as f32)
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
    fn inspect_intent_requires_fullmap_active_before_and_after_input() {
        let c = context();
        let mut s = enter_fullmap(c);
        let inspect = inspect_intent(c.scene, s.projection(c).unwrap());
        s.advance_with_inspect(press(2), c, 3, inspect);
        assert!(!s.active);
        assert_eq!(s.framing, Framing::Follow);

        s.hold = Hold::Enter(0.95);
        let mut held = press(0);
        held.fresh = [false; 8];
        s.advance_with_inspect(held, c, 3, inspect);
        assert!(s.active);
        assert_eq!(s.framing, Framing::Follow);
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
            for key in [3, 4, 5, 6] {
                s.advance(press(key), c, 3);
                let mut held = press(key);
                held.fresh = [false; 8];
                for _ in 0..100 {
                    s.advance(held, c, 3);
                }
                assert_eq!(s.framing, Framing::Inspect);
                assert_ne!(s.projection(c).unwrap().center_point(), player);
                s.advance(press(7), c, 3);
                assert_eq!(s.projection(c).unwrap(), initial);
                s.advance(Keys::default(), c, 3);
                s.advance(press(7), c, 3);
                s.advance(Keys::default(), c, 3);
                assert_eq!(s.framing, Framing::Inspect);
                assert_eq!(s.projection(c).unwrap(), initial);
            }
            s.advance(press(4), c, 3);
            assert_eq!(
                s.projection(c).unwrap().center_point(),
                player.shifted(Vec2::X * 3.0)
            );
            c.player = player.shifted(Vec2::new(3.0, -2.0));
            s.advance(press(7), c, 3);
            assert_eq!(s.projection(c).unwrap().center_point(), c.player);
            s.advance(press(0), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            let frozen = s.projection(c).unwrap();
            s.advance(press(7), c, 3);
            assert_eq!(s.projection(c).unwrap(), frozen);
            assert_eq!(s.framing, Framing::Inspect);
            c.player = c.player.shifted(Vec2::new(4.0, 5.0));
            assert_eq!(s.projection(c).unwrap(), frozen);
            s.advance(Keys::default(), c, 3);
            s.advance(press(2), c, 3);
            assert!(!s.active);
            s.advance(Keys::default(), c, 3);
            s.advance(press(0), c, 3);
            let mut held = press(0);
            held.fresh = [false; 8];
            for _ in 0..11 {
                s.advance(held, c, 3);
            }
            assert_eq!(s.projection(c).unwrap().center_point(), c.player);
            assert_eq!(s.projection(c).unwrap().pitch, frozen.pitch);
            s.reconcile(None, c.player);
            assert!(!s.active);
        }
    }

    #[test]
    fn canvas_zoom_ladder_is_reversible_and_resize_only_changes_coverage() {
        let mut c = context();
        c.scene = Some(MapScene::Canvas { revision: 5 });
        c.content = layout(Vec2::new(640.0, 480.0), c.scene);
        let mut map = enter_fullmap(c);
        assert_eq!(map.projection(c).unwrap().pitch, DEFAULT_PITCH);
        for _ in 0..3 {
            map.advance(press(1), c, 3);
        }
        for direction in [0, 1] {
            for i in 0..ZOOM.len() {
                let index = if direction == 0 {
                    i
                } else {
                    ZOOM.len() - 1 - i
                };
                let expected = ZOOM[index].0;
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
        assert_eq!(map.projection(c).unwrap().pitch, 4.0);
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
                    s.advance(press(1), c, 3);
                }
                let p = s.projection(c).unwrap();
                let span = p.content.size() / p.pitch;
                assert!(span.cmple(JOURNEY_MAX_SPAN + Vec2::splat(0.0001)).all());
                let [a, b] = p.visible();
                assert!(
                    b[0] - a[0] < JOURNEY_SAMPLE_COLUMNS as i64
                        && b[1] - a[1] < JOURNEY_SAMPLE_ROWS as i64
                );
                assert!(p.sample_count() <= JOURNEY_SAMPLE_COLUMNS * JOURNEY_SAMPLE_ROWS);
                assert_eq!(p.center_point(), c.player);
                assert_eq!(ruler_stride(p, c.scene), 10);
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
        held.fresh = [false; 8];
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
            assert_eq!(s.follow_hint(), "unfollow  \\");
            s.framing = Framing::Inspect;
            assert_eq!(s.follow_hint(), "  follow  \\");
            s.advance(press(7), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            assert_eq!(s.projection(c).unwrap().pitch, pitch);
            assert!(s.follow_hint() == "unfollow  \\");
            assert!(s.follow_hint().is_ascii());
            for _ in 0..4 {
                s.advance(press(7), c, 3);
            }
            assert_eq!(s.framing, Framing::Follow); // Repeated edge noise while held is latched.
            s.advance(Keys::default(), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            let followed = s.projection(c).unwrap();
            s.advance(press(7), c, 3);
            assert_eq!(s.framing, Framing::Inspect);
            assert_eq!(s.projection(c).unwrap(), followed);
            c.player = c.player.shifted(Vec2::new(10.5, -3.5));
            assert_eq!(s.projection(c).unwrap(), followed);
            s.advance(Keys::default(), c, 3);
            s.advance(press(7), c, 3);
            assert_eq!(s.projection(c).unwrap().pitch, pitch);
            s.advance(press(0), c, 3);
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
                s.advance(press(7), blocked, 3);
                s.advance(press(7), c, 3);
                assert_eq!(s.framing, prior);
                s.advance(Keys::default(), c, 3);
                s.advance(press(7), c, 3);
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
                MapScene::Canvas { revision } => MapScene::Canvas {
                    revision: revision + 1,
                },
            });
            s.advance(press(7), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(press(7), c, 3);
            assert_eq!(s.framing, Framing::Follow);
            s.advance(Keys::default(), c, 3);
            s.advance(press(7), c, 3);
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
            s.advance(press(0), c, 3);
        }
        let before = s.projection(c).unwrap();
        c.player = MapPoint::new([83, 59], Vec2::splat(0.5));
        s.advance(press(7), c, 3);
        let p = s.projection(c).unwrap();
        assert_eq!(p.pitch, before.pitch);
        assert!(p.center.x < 83.0 && p.center.y < 59.0);
        s.advance(Keys::default(), c, 3);
        s.advance(press(7), c, 3);
        assert_eq!(s.projection(c).unwrap(), p);
    }
    #[test]
    fn zoom_stops_are_reversible_and_keep_their_interval_across_resize() {
        for scene in [
            context().scene,
            Some(MapScene::Journey { revision: 3 }),
            Some(MapScene::Canvas { revision: 5 }),
        ] {
            let mut c = context();
            c.scene = scene;
            c.content = layout(Vec2::new(960.0, 640.0), scene);
            let mut map = enter_fullmap(c);
            let mut big = c;
            big.content = layout(Vec2::new(3840.0, 2160.0), scene);

            for _ in 0..6 {
                map.advance(press(0), c, 3);
            }
            for (key, strides) in [(1, [1, 2, 3, 5, 10]), (0, [10, 5, 3, 2, 1])] {
                let mut pitches = Vec::new();
                for stride in strides {
                    let small = map.projection(c).unwrap();
                    let large = map.projection(big).unwrap();
                    assert_eq!(ruler_stride(small, scene), stride);
                    assert_eq!(ruler_stride(large, scene), stride);
                    map.advance(Keys::default(), big, 3);
                    assert_eq!(map.projection(big).unwrap(), large);
                    assert_eq!(map.projection(c).unwrap().pitch, small.pitch);
                    pitches.push(small.pitch);
                    map.advance(press(key), c, 3);
                }
                assert!(pitches.windows(2).all(|pair| if key == 1 {
                    pair[0] > pair[1]
                } else {
                    pair[0] < pair[1]
                }));
                assert_eq!(map.projection(c).unwrap().pitch, *pitches.last().unwrap());
            }
        }
    }

    #[test]
    fn widest_stop_can_still_fit_a_large_level_in_a_small_window() {
        let scene = Some(MapScene::Level {
            revision: 2,
            index: 1,
            bounds: [[0, 0], [59, 83]],
        });
        let mut c = context();
        c.scene = scene;
        c.content = layout(Vec2::new(440.0, 320.0), scene);
        let mut map = enter_fullmap(c);
        let entry = map.projection(c).unwrap();
        map.advance(press(1), c, 3);
        let widest = map.projection(c).unwrap();
        let d = widest.dimensions.unwrap();
        assert!(widest.pitch < entry.pitch);
        assert_eq!(ruler_stride(widest, scene), 10);
        assert!(
            widest
                .project(Vec2::splat(-0.5))
                .cmpgt(widest.content.min)
                .all()
        );
        assert!(
            widest
                .project(d - Vec2::splat(0.5))
                .cmplt(widest.content.max)
                .all()
        );
    }
}
