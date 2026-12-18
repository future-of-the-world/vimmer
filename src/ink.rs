//! Attempt/visit-local ink stored as exact, undirected cell edges. Retracing never grows
//! history. Wide Canvas views can retain bounded drawings instead of resampling each pan.

use crate::{
    Preferences, art,
    game::Game,
    motion::{CELL, Motion},
    world::{Cell, Position, offset},
};
use bevy::{prelude::*, window::PrimaryWindow};
use std::collections::{HashMap, HashSet};

#[cfg(any(test, not(feature = "sampler-live")))]
#[path = "canvas_ink.rs"]
pub(crate) mod canvas;
#[cfg(any(test, target_arch = "wasm32"))]
#[path = "ink_export.rs"]
pub(crate) mod export;
#[path = "ink_live.rs"]
mod live;
#[path = "ink_pan.rs"]
mod pan;
#[cfg(any(
    test,
    feature = "sampler-live",
    all(feature = "sampler-experiment", target_arch = "wasm32")
))]
#[path = "sampler_lab.rs"]
pub(crate) mod sampler_lab;
#[path = "ink_smoke.rs"]
pub mod smoke;

const DIRECTIONS: [Cell; 4] = [[1, 0], [0, 1], [1, 1], [1, -1]];

#[derive(Clone, Debug, Default)]
pub struct Paths {
    // Slopes outside the unit edge lattice must retain both exact endpoints.
    vectors: HashSet<(Position, Position)>,
    edges: HashSet<(Cell, Cell)>,
    // Ink extending from either end of an unfinished edge. Keep these short tips
    // when interruption snaps the face backward, so already-drawn ink never shrinks.
    tips: HashMap<(Cell, Cell), [f32; 2]>,
    // Explicit pen-on stamps, bucketed locally so viewport sampling stays bounded.
    // Fraction bits deduplicate repeated stamps without snapping animated tails.
    dots: HashMap<Cell, HashSet<[u32; 2]>>,
    revision: u64,
    tile_changes: live::Changes,
    // Scene entry seeds a circular body at world zero. Explicit clearing removes
    // that historical seed; the renderer supplies a transient body under Vimmy.
    hide_spawn: bool,
    // Four exact phase grids share the ordinary edge/tip representation. Only
    // fractional starts need another grid; whole-cell history stays unchanged.
    shifted: HashMap<[u8; 2], Box<Paths>>,
}

#[cfg(feature = "perf")]
#[derive(Default, serde::Serialize)]
pub(crate) struct InkInventory {
    pub edges: usize,
    pub tips: usize,
    pub edge_slots: usize,
    pub tip_slots: usize,
    pub dots: usize,
    pub dot_slots: usize,
    pub dot_cells: usize,
    pub dot_cell_slots: usize,
    pub shifted_phases: usize,
    pub spawn: bool,
}

impl Paths {
    /// Public collection counts/capacity, not allocator bytes or GPU ownership.
    #[cfg(feature = "perf")]
    pub(crate) fn inventory(&self) -> InkInventory {
        let mut result = InkInventory {
            spawn: !self.hide_spawn,
            ..default()
        };
        for path in std::iter::once(self).chain(self.shifted.values().map(Box::as_ref)) {
            result.edges += path.edges.len();
            result.tips += path.tips.len();
            result.edge_slots += path.edges.capacity();
            result.tip_slots += path.tips.capacity();
            result.dot_cells += path.dots.len();
            result.dot_cell_slots += path.dots.capacity();
            for dots in path.dots.values() {
                result.dots += dots.len();
                result.dot_slots += dots.capacity();
            }
        }
        result.shifted_phases = self.shifted.len();
        result
    }

    pub fn without_spawn() -> Self {
        Self {
            hide_spawn: true,
            ..default()
        }
    }

    pub fn clear(&mut self) {
        let revision = self.revision.wrapping_add(1);
        *self = Self {
            revision,
            tile_changes: live::Changes::cleared(revision),
            ..Self::without_spawn()
        };
    }

    fn changed(&mut self, anchor: Cell, end: Option<Cell>) {
        self.revision = self.revision.wrapping_add(1);
        self.tile_changes.record(self.revision, anchor, end);
    }

    pub fn dot(&mut self, origin: Cell, fraction: Vec2) {
        let floor = fraction.floor();
        let cell = offset(origin, [floor.x as i64, floor.y as i64]);
        let local = (fraction - floor)
            .to_array()
            .map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        if cell == [0, 0] && local == [0, 0] && !self.hide_spawn {
            return; // The retained spawn seed already supplies this exact dot.
        }
        if self.dots.entry(cell).or_default().insert(local) {
            self.changed(cell, None);
        }
    }

    pub fn record_exact(&mut self, from: Position, halves: Cell, travel: f32) {
        let length = halves[0].unsigned_abs().max(halves[1].unsigned_abs());
        if length == 0 {
            return;
        }
        let [x, y] = halves.map(i64::abs);
        if (x != 0 && y != 0 && x != y) || length > 2 * u64::from(crate::motion::MAX_COUNTER) {
            let end = from.advance(halves);
            let edge = if halves < [0, 0] {
                (end, from)
            } else {
                (from, end)
            };
            if self.vectors.insert(edge) {
                self.revision = self.revision.wrapping_add(1);
            }
            return;
        }
        let direction = halves.map(i64::signum);
        let shifted = from.half != [0; 2];
        let path = if shifted {
            self.shifted.entry(from.half).or_default().as_mut()
        } else {
            &mut *self
        };
        let before = path.revision;
        if travel >= 1.0 {
            // A settled move has an exact half-cell length. Don't round-trip
            // through a progress ratio or the stored half tip can drift off-grid.
            let covered = direction.map(|axis| axis * (length / 2) as i64);
            path.record(from.cell, covered);
            if !length.is_multiple_of(2) {
                path.record_tip(offset(from.cell, covered), direction, 0.5);
            }
        } else {
            let cells = length.div_ceil(2);
            let delta = direction.map(|axis| axis * cells as i64);
            let progress = length as f32 * 0.5 / cells as f32 * travel;
            path.record_progress(from.cell, delta, progress);
        }
        if shifted && path.revision != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn record(&mut self, from: Cell, delta: Cell) {
        let length = delta[0].unsigned_abs().max(delta[1].unsigned_abs());
        let direction = delta.map(i64::signum);
        let mut a = from;
        for _ in 0..length {
            let b = offset(a, direction);
            let edge = if a < b { (a, b) } else { (b, a) };
            if self.edges.insert(edge) {
                self.tips.remove(&edge);
                self.changed(edge.0, Some(edge.1));
            }
            a = b;
        }
    }

    pub fn record_progress(&mut self, from: Cell, delta: Cell, travel: f32) {
        let distance = delta[0].unsigned_abs().max(delta[1].unsigned_abs()) as f64
            * f64::from(travel.clamp(0.0, 1.0));
        let whole = distance.floor() as i64;
        let covered = delta.map(|axis| axis.signum() * whole);
        self.record(from, covered);
        let fraction = (distance - whole as f64) as f32;
        if fraction > 0.0 {
            self.record_tip(offset(from, covered), delta.map(i64::signum), fraction);
        }
    }

    fn record_tip(&mut self, a: Cell, direction: Cell, fraction: f32) {
        let b = offset(a, direction);
        let (edge, side) = if a < b { ((a, b), 0) } else { ((b, a), 1) };
        if self.edges.contains(&edge) {
            return;
        }
        let tip = self.tips.entry(edge).or_default();
        if fraction > tip[side] {
            tip[side] = fraction;
            if tip[0] + tip[1] >= 1.0 {
                self.edges.insert(edge);
                self.tips.remove(&edge);
            }
            self.changed(edge.0, Some(edge.1));
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Shared centerline in cell units relative to an exact integer origin.
    /// Query only nearby edges, including permanent partial interruption tips.
    pub fn segments(&self, origin: Cell, bounds: [i32; 4]) -> Vec<(Vec2, Vec2)> {
        let [left, right, bottom, top] = bounds;
        let mut segments = Vec::new();
        let mut sample = |[x, y]: Cell| {
            let a = offset(origin, [x, y]);
            let point = Vec2::new(x as f32, y as f32);
            if a == [0, 0] && !self.hide_spawn {
                segments.push((point, point));
            }
            if let Some(dots) = self.dots.get(&a) {
                for fraction in dots {
                    let dot = point + Vec2::from_array(fraction.map(f32::from_bits));
                    segments.push((dot, dot));
                }
            }
            for direction in DIRECTIONS {
                let b = offset(a, direction);
                let delta = Vec2::new(direction[0] as f32, direction[1] as f32);
                if self.edges.contains(&(a, b)) {
                    segments.push((point, point + delta));
                } else if let Some(tips) = self.tips.get(&(a, b)) {
                    if tips[0] > 0.0 {
                        segments.push((point, point + delta * tips[0]));
                    }
                    if tips[1] > 0.0 {
                        segments.push((point + delta * (1.0 - tips[1]), point + delta));
                    }
                }
            }
        };
        let [left, right, bottom, top] = [left, right, bottom, top].map(i64::from);
        if left <= right && bottom <= top {
            let area = ((right - left + 1) as u64).saturating_mul((top - bottom + 1) as u64);
            let slots = self.edges.capacity() + self.tips.capacity() + self.dots.capacity();
            // At wide zoom stops, prefer sparse anchors when even scanning the
            // allocated buckets is cheaper than sampling all the empty cells.
            if area > 11_000 && slots as u64 <= area / 8 {
                let mut anchors = Vec::new();
                for cell in self
                    .edges
                    .iter()
                    .map(|&(a, _)| a)
                    .chain(self.tips.keys().map(|&(a, _)| a))
                    .chain(self.dots.keys().copied())
                    .chain((!self.hide_spawn).then_some([0, 0]))
                {
                    let [x, y] = [
                        cell[0].wrapping_sub(origin[0]),
                        cell[1].wrapping_sub(origin[1]),
                    ];
                    if (left..=right).contains(&x) && (bottom..=top).contains(&y) {
                        anchors.push([x, y]);
                    }
                }
                anchors.sort_unstable();
                anchors.dedup();
                anchors.into_iter().for_each(&mut sample);
            } else {
                for x in left..=right {
                    for y in bottom..=top {
                        sample([x, y]);
                    }
                }
            }
        }
        let local = |p: Position| crate::world::relative(p.cell, origin) + p.fraction();
        for &(from, to) in &self.vectors {
            let (a, b) = (local(from), local(to));
            let (min, max) = (a.min(b), a.max(b));
            if max.x >= left as f32
                && min.x <= right as f32
                && max.y >= bottom as f32
                && min.y <= top as f32
            {
                segments.push((a, b));
            }
        }
        for (phase, path) in &self.shifted {
            let shift = Vec2::new(f32::from(phase[0]), f32::from(phase[1])) * 0.5;
            segments.extend(
                path.segments(origin, bounds)
                    .into_iter()
                    .filter(|(a, b)| a != b)
                    .map(|(a, b)| (a + shift, b + shift)),
            );
        }
        segments
    }

    fn visible(&self, origin: Cell, bounds: [i32; 4]) -> Vec<(Vec2, Vec2)> {
        self.segments(origin, bounds)
            .into_iter()
            .map(|(a, b)| (a * CELL + Vec2::Y * 30.0, b * CELL + Vec2::Y * 30.0))
            .collect()
    }
}

#[derive(Component)]
pub struct Stroke;

#[derive(Resource)]
pub struct Canvas {
    settled: Handle<Mesh>,
    growing: Handle<Mesh>,
    entities: [Entity; 2],
    cached: Option<(u64, u64, Cell, [i32; 4])>,
    overview: pan::Overview,
    live: live::ActiveTiles,
    tip: Option<(Vec2, Vec2)>,
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    // Even hidden meshes need nonempty GPU buffers on Bevy 0.19. Keep a valid
    // placeholder and hide absent strokes instead of uploading empty geometry.
    let layer = crate::scene::world_layer(commands);
    let dot = [(Vec2::ZERO, Vec2::ZERO)];
    let settled = meshes.add(art::ink_mesh(&dot));
    let growing = meshes.add(art::ink_mesh(&dot));
    let material = materials.add(art::BODY_INK);
    let entities = [&settled, &growing].map(|mesh| {
        commands
            .spawn((
                Stroke,
                ChildOf(layer),
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material.clone()),
                // Keep return entries, targets and blocks readable over old ink.
                Transform::from_xyz(0.0, 0.0, 1.0),
                Visibility::Hidden,
            ))
            .id()
    });
    commands.insert_resource(Canvas {
        settled,
        growing,
        entities,
        cached: None,
        overview: pan::Overview::default(),
        live: live::ActiveTiles::new(layer, material),
        tip: None,
    });
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    mut commands: Commands,
    mut tiles: Query<&mut Transform, With<live::TileInk>>,
    motion: Res<Motion>,
    game: Res<Game>,
    prefs: Res<Preferences>,
    buffer: Option<Res<crate::buffer::TextBuffer>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut canvas: ResMut<Canvas>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut strokes: Query<&mut Visibility, With<Stroke>>,
    map: Option<Res<crate::map_view::MapState>>,
) {
    // Keep valid keys and child visibility intact while the parent hides them.
    // Exit validates against the current public snapshot before propagation.
    if map.as_ref().is_some_and(|m| m.active) {
        return;
    }
    let pose = crate::map_view::display_pose(map.as_deref(), motion.pose(prefs.motion.reduced()));
    let (center, scale) = crate::canvas_framing(&pose, map.as_deref());
    let half = Vec2::new(window.width(), window.height()) * (0.5 * scale) + Vec2::splat(CELL * 2.0);
    let min = (center - half) / CELL;
    let max = (center + half) / CELL;
    let bounds = [
        min.x.floor() as i32,
        max.x.ceil() as i32,
        min.y.floor() as i32,
        max.y.ceil() as i32,
    ];
    let wide_canvas =
        game.mode == crate::game::Mode::Canvas && crate::wide_canvas(scale, prefs.mobile_viewer);
    let playing = buffer.is_some_and(|buffer| buffer.owns_movement(&motion));
    // Desktop drawing can pause between every pair of strokes. Keep the
    // tiles resident through those pauses instead of rebuilding both meshes.
    let active = playing
        || (!prefs.mobile_viewer
            && (motion.moving() || motion.replaying() || canvas.live.retained(game.revision)));
    let tiled = wide_canvas
        && active
        && motion.ink.vectors.is_empty()
        && canvas.live.update(
            &mut commands,
            &mut meshes,
            &mut tiles,
            &motion.ink,
            game.revision,
            pose.origin,
            bounds,
            prefs.mobile_viewer,
        );
    if tiled {
        if canvas.cached.take().is_some() {
            *strokes.get_mut(canvas.entities[0]).expect("settled stroke") = Visibility::Hidden;
        }
    } else {
        canvas.live.clear(&mut commands);
        let cached = canvas.cached;
        let overview = if !wide_canvas || playing {
            None
        } else if !prefs.mobile_viewer {
            canvas
                .overview
                .desktop_bounds(&motion, game.revision, pose.origin, bounds, cached)
        } else if !motion.moving() {
            canvas
                .overview
                .bounds(&motion.ink, game.revision, pose.origin)
        } else {
            None
        };
        paint_settled(
            &motion,
            pose.origin,
            game.revision,
            bounds,
            overview,
            &mut canvas,
            &mut meshes,
            &mut strokes,
        );
    }
    let tip = motion
        .trace_tip(pose.origin)
        .map(|(from, to)| (from * CELL + Vec2::Y * 30.0, to * CELL + Vec2::Y * 30.0));
    if canvas.tip != tip {
        *strokes.get_mut(canvas.entities[1]).expect("growing stroke") = if let Some(segment) = tip {
            *meshes.get_mut(&canvas.growing).expect("growing ink mesh") =
                crate::profile::timed(crate::profile::Stage::WorldInkMesh, || {
                    crate::profile::built(
                        crate::profile::Stage::WorldInkMesh,
                        art::ink_mesh(&[segment]),
                    )
                });
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        canvas.tip = tip;
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_settled(
    motion: &Motion,
    origin: Cell,
    attempt: u64,
    bounds: [i32; 4],
    overview: Option<pan::Bounds>,
    canvas: &mut Canvas,
    meshes: &mut Assets<Mesh>,
    strokes: &mut Query<&mut Visibility, With<Stroke>>,
) {
    let sample_bounds = overview.unwrap_or(bounds);
    let key = (attempt, motion.ink.revision, origin, sample_bounds);
    if canvas.cached != Some(key) {
        // If the last viewport already included every anchor, keep its mesh
        // when playback settles rather than uploading the same drawing again.
        let already_complete = overview.is_some()
            && canvas.cached.is_some_and(|(scene, ink, origin, old)| {
                (scene, ink, origin) == (key.0, key.1, key.2) && pan::contains(old, sample_bounds)
            });
        if !already_complete {
            let segments = crate::profile::timed(crate::profile::Stage::WorldInkSample, || {
                motion.ink.visible(origin, sample_bounds)
            });
            *strokes.get_mut(canvas.entities[0]).expect("settled stroke") = if segments.is_empty() {
                Visibility::Hidden
            } else {
                *meshes.get_mut(&canvas.settled).expect("settled ink mesh") =
                    crate::profile::timed(crate::profile::Stage::WorldInkMesh, || {
                        crate::profile::built(
                            crate::profile::Stage::WorldInkMesh,
                            art::ink_mesh(&segments),
                        )
                    });
                Visibility::Inherited
            };
        }
        canvas.cached = Some(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        game::{LEVELS_PORTAL, Mode},
        level::Levels,
        mission::Mission,
        motion::{Direction, STEP_SECONDS},
        world::{DEFAULT_SEED, Terrain},
    };

    const VIEW: Vec2 = Vec2::new(960.0, 640.0);
    const NONE: [bool; 4] = [false; 4];

    #[test]
    fn fractional_ink_retains_exact_endpoints_and_retracing_does_not_grow_history() {
        for half in [[0, 0], [1, 0], [0, 1], [1, 1]] {
            for delta in [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, -1]] {
                let mut paths = Paths::default();
                let from = Position {
                    cell: [4, -3],
                    half,
                };
                paths.record_exact(from, delta, 1.0);
                let revision = paths.revision();
                paths.record_exact(from, delta, 1.0);
                assert_eq!(paths.revision(), revision);
                let start = Vec2::new(4.0, -3.0) + from.fraction();
                let end = start + Vec2::new(delta[0] as f32, delta[1] as f32) * 0.5;
                let segments = paths.segments([0, 0], [-8, 8, -8, 8]);
                assert!(
                    segments
                        .iter()
                        .any(|&(a, b)| (a == start && b == end) || (a == end && b == start))
                );
            }
        }
    }

    fn install_ink(app: &mut App) {
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            );
    }

    fn paint_app() -> App {
        let mut app = App::new();
        install_ink(&mut app);
        app.init_resource::<Preferences>()
            .init_resource::<Motion>()
            .insert_resource(Game::new(DEFAULT_SEED))
            .add_systems(Update, paint);
        app.world_mut().spawn((
            Window {
                resolution: (960, 640).into(),
                ..default()
            },
            PrimaryWindow,
        ));
        app.update();
        app
    }

    #[test]
    fn wide_desktop_canvas_reuses_settled_ink_until_the_drawing_changes() {
        use crate::tests::{advance, mode_app, tap};

        let mut app = mode_app(Mode::Canvas);
        install_ink(&mut app);
        app.add_systems(PostUpdate, paint);
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [60, 0]);
        advance(&mut app, 0.0);
        let key = |app: &App| app.world().resource::<Canvas>().cached.unwrap();
        assert!(key(&app).3[1] < 60);
        tap(&mut app, &[KeyCode::KeyI]);
        tap(&mut app, &[KeyCode::KeyI]);
        let complete = key(&app);
        assert!(complete.3[1] >= 59);
        for button in [
            KeyCode::ArrowRight,
            KeyCode::KeyI,
            KeyCode::ArrowDown,
            KeyCode::KeyI,
        ] {
            tap(&mut app, &[button]);
            assert_eq!(key(&app), complete);
        }
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([60, 0], [4, 0]);
        advance(&mut app, 0.0);
        assert_ne!(key(&app).1, complete.1);
        // A fresh revision renders the viewport, not a second complete mesh.
        assert!(key(&app).3[1] > 63);
        tap(&mut app, &[KeyCode::ArrowRight]);
        assert_eq!(key(&app).3[1], 63);
        app.world_mut().resource_mut::<Motion>().clear_ink();
        advance(&mut app, 0.0);
        let settled = app.world().resource::<Canvas>().entities[0];
        assert_eq!(
            app.world().get::<Visibility>(settled),
            Some(&Visibility::Hidden)
        );
    }

    #[test]
    fn wide_desktop_drawing_keeps_tiles_between_moves_and_retires_them_on_exit() {
        use crate::tests::{advance, mode_app, tap};

        let mut app = mode_app(Mode::Canvas);
        install_ink(&mut app);
        app.add_systems(PostUpdate, paint);
        advance(&mut app, 0.0);
        for key in [KeyCode::KeyI, KeyCode::KeyI, KeyCode::KeyL] {
            tap(&mut app, &[key]);
        }
        let mut tiles = app
            .world_mut()
            .query_filtered::<Entity, With<live::TileInk>>();
        let first = tiles.single(app.world()).unwrap();
        let settled = app.world().resource::<Canvas>().entities[0];
        assert_eq!(
            app.world().get::<Visibility>(settled),
            Some(&Visibility::Hidden)
        );
        for key in [KeyCode::ArrowRight, KeyCode::KeyL, KeyCode::KeyI] {
            tap(&mut app, &[key]);
            assert_eq!(tiles.single(app.world()).unwrap(), first);
        }
        app.world_mut().resource_mut::<Motion>().clear_ink();
        advance(&mut app, 0.0);
        assert_eq!(tiles.iter(app.world()).count(), 0);
        tap(&mut app, &[KeyCode::KeyL]);
        assert_ne!(tiles.single(app.world()).unwrap(), first);
        tap(&mut app, &[KeyCode::KeyO]);
        tap(&mut app, &[KeyCode::KeyO]);
        assert_eq!(tiles.iter(app.world()).count(), 0);
        assert_eq!(
            app.world().get::<Visibility>(settled),
            Some(&Visibility::Inherited)
        );
    }

    #[test]
    fn explicit_clear_hides_both_strokes_without_empty_uploads_or_spawn_seed() {
        let mut app = paint_app();
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            motion.ink.record([0, 0], [3, 0]);
            motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
            motion.tick(STEP_SECONDS * 0.4, &[], NONE, true, false, VIEW);
        }
        app.update();
        assert!(app.world().resource::<Canvas>().tip.is_some());
        let scene = app.world().resource::<Game>().revision;
        let ink = app.world().resource::<Motion>().ink.revision();
        app.world_mut().resource_mut::<Motion>().clear_ink();
        app.update();
        let canvas = app.world().resource::<Canvas>();
        assert_eq!(canvas.cached.unwrap().0, scene);
        assert!(canvas.cached.unwrap().1 > ink);
        assert!(canvas.tip.is_none());
        for (entity, mesh) in canvas
            .entities
            .iter()
            .zip([&canvas.settled, &canvas.growing])
        {
            assert_eq!(
                *app.world().get::<Visibility>(*entity).unwrap(),
                Visibility::Hidden
            );
            assert!(
                app.world()
                    .resource::<Assets<Mesh>>()
                    .get(mesh)
                    .unwrap()
                    .count_vertices()
                    > 3
            );
        }
        assert!(
            app.world()
                .resource::<Motion>()
                .ink
                .segments([0, 0], [-5, 5, -5, 5])
                .is_empty()
        );
        app.update();
        assert!(app.world().resource::<Canvas>().tip.is_none());
    }

    #[test]
    fn scene_reset_replaces_settled_and_growing_ink_with_only_the_spawn_circle() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = paint_app();
        let levels =
            Levels::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
                .unwrap();
        app.insert_resource(levels)
            .insert_resource(Mission::fixed([0, 0]));
        let mesh = app.world().resource::<Canvas>().settled.clone();
        let snapshot = |app: &App| {
            format!(
                "{:?}",
                app.world().resource::<Assets<Mesh>>().get(&mesh).unwrap()
            )
        };
        let circle = snapshot(&app);
        for destination in [Mode::Journey, Mode::Hub, Mode::Level(0)] {
            {
                let mut motion = app.world_mut().resource_mut::<Motion>();
                motion.ink.record([0, 0], [3, 0]);
                motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
                motion.tick(STEP_SECONDS * 0.4, &[], NONE, true, false, VIEW);
            }
            app.update();
            assert!(app.world().resource::<Canvas>().tip.is_some());
            assert_ne!(snapshot(&app), circle);
            app.world_mut()
                .run_system_once(
                    move |levels: Res<Levels>,
                          mut game: ResMut<Game>,
                          mut motion: ResMut<Motion>,
                          mut mission: ResMut<Mission>| {
                        game.enter(destination, &levels, &mut motion, &mut mission);
                    },
                )
                .unwrap();
            app.update();
            let canvas = app.world().resource::<Canvas>();
            assert_eq!(
                canvas.cached.as_ref().unwrap().0,
                app.world().resource::<Game>().revision
            );
            assert!(canvas.tip.is_none());
            assert_eq!(
                app.world().get::<Visibility>(canvas.entities[1]),
                Some(&Visibility::Hidden)
            );
            assert_eq!(
                snapshot(&app),
                circle,
                "old ink or a teleport connector survived the entry"
            );
            assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 2);
        }
    }

    #[test]
    fn canvas_reuses_two_nonempty_meshes_and_hides_absent_strokes() {
        let mut app = paint_app();
        let entities = app.world().resource::<Canvas>().entities;
        assert_eq!(
            *app.world().get::<Visibility>(entities[0]).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            *app.world().get::<Visibility>(entities[1]).unwrap(),
            Visibility::Hidden
        );
        for direction in [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ] {
            app.world_mut().resource_mut::<Motion>().tick(
                0.0,
                &[direction],
                NONE,
                true,
                false,
                VIEW,
            );
            app.world_mut().resource_mut::<Motion>().tick(
                STEP_SECONDS * 0.5,
                &[],
                NONE,
                true,
                false,
                VIEW,
            );
            app.update();
            assert_eq!(
                *app.world().get::<Visibility>(entities[1]).unwrap(),
                Visibility::Inherited
            );
            app.world_mut().resource_mut::<Motion>().interrupt();
            app.update();
            assert_eq!(
                *app.world().get::<Visibility>(entities[1]).unwrap(),
                Visibility::Hidden
            );
        }
        // A whole move from a half-cell start must not ink a diagonal from
        // the neighboring integer anchor. The growing mesh shares trace_tip.
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            *motion = Motion::default();
            motion.subtract_half();
            motion.tick(0.0, &[Direction::Right], NONE, true, false, VIEW);
            motion.tick(STEP_SECONDS, &[], NONE, true, false, VIEW);
            motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
            motion.tick(STEP_SECONDS * 0.5, &[], NONE, true, false, VIEW);
        }
        app.update();
        assert_eq!(
            app.world().resource::<Canvas>().tip,
            Some((
                Vec2::new(CELL * 0.5, 30.0),
                Vec2::new(CELL * 0.5, 30.0 + CELL * 0.5)
            ))
        );
        app.world_mut()
            .resource_mut::<Motion>()
            .tick(STEP_SECONDS, &[], NONE, true, false, VIEW);
        app.world_mut().resource_mut::<Motion>().cell = [1000, 1000];
        app.update();
        assert_eq!(
            *app.world().get::<Visibility>(entities[0]).unwrap(),
            Visibility::Hidden
        );
        let assets = app.world().resource::<Assets<Mesh>>();
        assert_eq!(assets.len(), 2);
        let canvas = app.world().resource::<Canvas>();
        for handle in [&canvas.settled, &canvas.growing] {
            assert!(assets.get(handle).unwrap().count_vertices() > 3);
            assert!(!assets.get(handle).unwrap().indices().unwrap().is_empty());
        }
    }

    #[test]
    fn motion_inks_only_actual_travel_including_clipped_and_interrupted_steps() {
        for reduced in [false, true] {
            let mut motion = Motion::new(Terrain::fixed([[0, 0], [1, 0], [2, 0]]));
            motion.add_speed(8);
            motion.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            assert_eq!(motion.ink.edges.len(), if reduced { 2 } else { 0 });
            if !reduced {
                motion.tick(STEP_SECONDS * 0.5, &[], NONE, true, false, VIEW);
                assert_eq!(motion.pose(false).ground, Vec2::X * CELL);
                assert!(
                    motion.ink.edges.is_empty(),
                    "unfinished path stays in growing mesh"
                );
            }
            motion.interrupt();
            let stopped = if reduced { 2 } else { 1 };
            assert_eq!(motion.cell, [stopped, 0]);
            assert_eq!(motion.ink.edges.len(), stopped as usize);
            let before = motion.ink.revision;
            motion.tick(0.0, &[Direction::Up], NONE, true, reduced, VIEW);
            assert_eq!(
                motion.ink.revision, before,
                "blocked input must not leave ink"
            );
            motion.tick(0.0, &[Direction::Left], NONE, true, reduced, VIEW);
            motion.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
            assert_eq!(motion.ink.revision, before, "retracing only moves the face");
        }
    }

    #[test]
    fn batch_inks_every_leg_but_recording_and_unplayed_commands_leave_no_ink() {
        let mut motion = Motion::default();
        motion.hold_input(true, true);
        motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
        motion.tick(0.0, &[Direction::Right], NONE, true, false, VIEW);
        assert!(motion.ink.edges.is_empty());
        motion.hold_input(false, false);
        motion.tick(0.0, &[], NONE, true, false, VIEW);
        motion.tick(STEP_SECONDS, &[], NONE, true, false, VIEW);
        assert!(
            motion.landings().is_empty(),
            "first leg is not a mission landing"
        );
        assert_eq!(motion.ink.edges.len(), 1);
        motion.tick(0.0, &[], NONE, false, false, VIEW);
        assert_eq!(motion.ink.edges.len(), 1, "blur does not skip animation");
        motion.tick(STEP_SECONDS, &[], NONE, false, false, VIEW);
        assert_eq!(motion.ink.edges.len(), 2, "replay keeps inking after blur");
    }

    #[test]
    fn every_scene_entry_starts_with_clean_ink_without_connecting_maps() {
        let levels =
            Levels::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
                .unwrap();
        for mode in [
            crate::motion::MotionMode::Full,
            crate::motion::MotionMode::Reduced,
            crate::motion::MotionMode::None,
        ] {
            let mut game = Game::new(DEFAULT_SEED);
            let mut motion = Motion::default();
            let mut mission = Mission::fixed([0, 0]);
            game.enter(Mode::Hub, &levels, &mut motion, &mut mission);
            motion.add_speed(1);
            motion.tick_mode(0.0, &[Direction::Right], NONE, true, mode, VIEW);
            if mode == crate::motion::MotionMode::Full {
                motion.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
            }
            assert!(motion.landings().contains(&LEVELS_PORTAL));
            game.tick(0.0, &levels, &mut motion, &mut mission);
            assert_eq!(game.mode, Mode::Level(0));
            assert!(
                motion.ink.edges.is_empty(),
                "selection travel belongs to hub only"
            );
            for destination in [
                Mode::Level(0),
                Mode::Hub,
                Mode::Journey,
                Mode::Hub,
                Mode::Journey,
                Mode::Level(1),
                Mode::Level(0),
            ] {
                motion.ink.record([0, 0], [0, 1]);
                motion.ink.record_progress([0, 1], [0, 1], 0.3);
                motion.ink.record_exact(
                    Position {
                        cell: [0, 0],
                        half: [1, 0],
                    },
                    [0, 1],
                    1.0,
                );
                assert!(
                    !motion.ink.edges.is_empty()
                        && !motion.ink.tips.is_empty()
                        && !motion.ink.shifted.is_empty()
                );
                let revision = game.revision;
                game.enter(destination, &levels, &mut motion, &mut mission);
                assert_ne!(game.revision, revision);
                assert!(motion.ink.edges.is_empty());
                assert!(motion.ink.tips.is_empty());
                assert!(motion.ink.shifted.is_empty());
                assert_eq!(motion.ink.revision(), 0);
                assert_eq!(
                    motion.ink.segments([0, 0], [-3, 3, -3, 3]),
                    vec![(Vec2::ZERO, Vec2::ZERO)]
                );
                assert_eq!(motion.cell, [0, 0]);
                assert!(!motion.moving() && !motion.replaying());
            }
        }
    }

    #[test]
    fn retracing_both_directions_does_not_change_the_ink() {
        let mut ink = Paths::default();
        ink.record([0, 0], [0, 1]);
        let before = ink.visible([0, 0], [-2, 2, -2, 2]);
        ink.record([0, 1], [0, -1]);
        assert_eq!(ink.revision, 1);
        assert_eq!(ink.visible([0, 0], [-2, 2, -2, 2]), before);
        for delta in [[8, 0], [0, 8], [8, 8], [8, -8]] {
            let mut ink = Paths::default();
            ink.record([0, 0], delta);
            ink.record(delta, delta.map(|v| -v));
            assert_eq!(ink.edges.len(), 8);
        }
    }

    #[test]
    fn partial_tips_are_permanent_deduplicated_and_merge_only_when_connected() {
        let mut ink = Paths::default();
        ink.record_progress([0, 0], [1, 0], 0.3);
        let before = ink.visible([0, 0], [-2, 2, -2, 2]);
        let revision = ink.revision;
        ink.record_progress([0, 0], [1, 0], 0.2);
        assert_eq!(ink.visible([0, 0], [-2, 2, -2, 2]), before);
        assert_eq!(ink.revision, revision);
        ink.record_progress([1, 0], [-1, 0], 0.4);
        assert_eq!(ink.tips.len(), 1);
        assert!(ink.edges.is_empty(), "do not bridge untraveled gaps");
        ink.record_progress([1, 0], [-1, 0], 0.75);
        assert_eq!(ink.edges.len(), 1);
        assert!(ink.tips.is_empty());
        let revision = ink.revision;
        ink.record_progress([0, 0], [1, 0], 0.5);
        assert_eq!(ink.revision, revision);
    }

    #[test]
    fn large_sparse_sampling_matches_local_scan_for_wrapped_edges_tips_dots_and_phases() {
        for origin in [[0, 0], [i64::MAX - 1, i64::MIN + 1]] {
            let mut ink = Paths::default();
            ink.record(offset(origin, [-8, -8]), [4, 4]);
            ink.record_progress(offset(origin, [3, 4]), [1, 0], 0.75);
            ink.dot(offset(origin, [-2, 15]), Vec2::new(0.375, 0.625));
            ink.record_exact(
                Position {
                    cell: offset(origin, [15, 15]),
                    half: [1, 1],
                },
                [7, 0],
                1.0,
            );
            ink.record(offset(origin, [-220, 4]), [10, 0]);
            let window = [-180, 180, -120, 120];
            let sparse = ink.segments(origin, window);
            assert!(sparse.len() > 5);
            // Force the local-scan path without changing any drawing data.
            for path in std::iter::once(&mut ink.edges)
                .chain(ink.shifted.values_mut().map(|path| &mut path.edges))
            {
                path.reserve(20_000);
            }
            assert_eq!(sparse, ink.segments(origin, window));
        }
    }

    #[test]
    fn interruption_extends_ink_to_the_stop_in_every_direction() {
        for direction in [
            [1, 0],
            [-1, 0],
            [0, 1],
            [0, -1],
            [1, 1],
            [-1, 1],
            [1, -1],
            [-1, -1],
        ] {
            // Smoothstep at these times is approximately 0.01 and 0.515 cells.
            for (elapsed, halves) in [(0.06, 1), (0.51, 2)] {
                let mut motion = Motion::default();
                let presses: Vec<_> = Direction::ALL
                    .into_iter()
                    .filter(|d| {
                        let delta = d.delta();
                        delta.x != 0.0 && delta.x as i64 == direction[0]
                            || delta.y != 0.0 && delta.y as i64 == direction[1]
                    })
                    .collect();
                motion.tick(0.0, &presses, NONE, true, false, VIEW);
                motion.tick(STEP_SECONDS * elapsed, &[], NONE, true, false, VIEW);
                motion.interrupt();
                let segments = motion.ink.visible([0, 0], [-2, 2, -2, 2]);
                let stop = Position::whole([0, 0]).advance(direction.map(|axis| axis * halves));
                assert_eq!(motion.position(), stop);
                assert_eq!(motion.ink.edges.len(), usize::from(halves == 2));
                assert_eq!(motion.ink.tips.len(), usize::from(halves == 1));
                let tip = Vec2::new(direction[0] as f32, direction[1] as f32)
                    * CELL
                    * (halves as f32 * 0.5)
                    + Vec2::Y * 30.0;
                assert!(
                    segments
                        .iter()
                        .any(|(a, b)| a.distance(tip) < 0.001 || b.distance(tip) < 0.001)
                );
            }
        }
    }

    #[cfg(feature = "perf")]
    #[test]
    fn inventory_includes_pen_on_dot_buckets_and_releases_them_on_clear() {
        let mut ink = Paths::default();
        for fraction in [Vec2::splat(0.25), Vec2::splat(0.75), Vec2::splat(0.25)] {
            ink.dot([2, 0], fraction);
        }
        let inventory = ink.inventory();
        assert_eq!(inventory.dots, 2);
        assert_eq!(inventory.dot_cells, 1);
        assert!(inventory.dot_slots >= inventory.dots);
        assert!(inventory.dot_cell_slots >= inventory.dot_cells);
        ink.clear();
        let inventory = ink.inventory();
        assert_eq!(
            (
                inventory.dots,
                inventory.dot_slots,
                inventory.dot_cells,
                inventory.dot_cell_slots
            ),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn off_grid_dots_are_exact_local_and_clear_with_all_history() {
        let mut ink = Paths::default();
        ink.clear();
        let origin = [i64::MAX - 10, i64::MIN + 10];
        ink.dot(origin, Vec2::new(-0.125, 0.625));
        let point = Vec2::new(-0.125, 0.625);
        assert_eq!(ink.segments(origin, [-2, 2, -2, 2]), vec![(point, point)]);
        assert!(ink.segments([0, 0], [-2, 2, -2, 2]).is_empty());
        let revision = ink.revision();
        ink.dot(origin, point);
        assert_eq!(ink.revision(), revision);
        ink.clear();
        assert!(ink.segments(origin, [-2, 2, -2, 2]).is_empty());
    }

    #[test]
    fn old_ink_returns_to_view_and_keeps_integer_precision() {
        let mut ink = Paths::default();
        let origin = [i64::MAX - 100, i64::MIN + 100];
        ink.record(origin, [3, 0]);
        assert!(
            ink.visible([0, 0], [-2, 2, -2, 2])
                .iter()
                .all(|(a, b)| a == b)
        );
        let segments = ink.visible(origin, [-2, 4, -2, 2]);
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0], (Vec2::new(0.0, 30.0), Vec2::new(80.0, 30.0)));
        assert_eq!(ink.visible(origin, [-2, 4, -2, 2]), segments);
    }

    #[test]
    fn visible_geometry_is_bounded_by_the_viewport_not_total_history() {
        let mut ink = Paths::default();
        ink.record([0, 0], [100_000, 0]);
        assert_eq!(ink.visible([50_000, 0], [-2, 2, -2, 2]).len(), 5);
    }
    #[test]
    fn canvas_has_no_synthetic_idle_or_inkless_tip() {
        use crate::{command::Command, motion::MotionMode};
        let mut app = paint_app();
        let mut m = app.world_mut().resource_mut::<Motion>();
        for command in [Command::ReverseInk, Command::Move(vec![Direction::Right])] {
            let input = command.input(&mut m);
            m.handle_input(input, 0.0, true, MotionMode::None, VIEW);
        }
        app.update();
        let m = app.world().resource::<Motion>();
        assert_eq!(m.cell, [1, 0]);
        assert_eq!(
            m.ink.segments([0, 0], [-2, 2, -2, 2]),
            vec![(Vec2::ZERO, Vec2::ZERO), (Vec2::X, Vec2::X)]
        );
        let canvas = app.world().resource::<Canvas>();
        assert_eq!(canvas.tip, None);
        assert_eq!(
            app.world().get::<Visibility>(canvas.entities[1]),
            Some(&Visibility::Hidden)
        );
    }
}
