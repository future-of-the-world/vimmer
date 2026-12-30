//! Same-update screen meshes; only public committed Paths and their tip are sampled.
#[cfg(feature = "canvas-grid-trial")]
#[path = "fullmap_grid_trial.rs"]
mod grid_trial;
#[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
#[path = "fullmap_settled_payload_trial.rs"]
mod settled_payload_trial;
#[path = "fullmap_smoke.rs"]
pub mod smoke;
use super::*;
use crate::map_view::{
    self, Context, GRID_MIN_PITCH, Keys, MapPoint, MapScene, MapState, Projection,
};
use crate::{game::HeldAction, motion::Direction};

pub fn keys(input: &ButtonInput<KeyCode>) -> Keys {
    use KeyCode::*;
    let down = |key| input.pressed(key);
    let fresh = |key| input.just_pressed(key);
    let edge = |a, b| (fresh(a) || fresh(b)) && !(down(a) && !fresh(a) || down(b) && !fresh(b));
    let escape = crate::input::plain_key(input);
    Keys {
        down: [
            down(Equal) || down(NumpadAdd),
            down(Minus) || down(NumpadSubtract),
            escape && down(Escape),
            down(ArrowLeft),
            down(ArrowRight),
            down(ArrowDown),
            down(ArrowUp),
            down(Backslash),
        ],
        fresh: [
            edge(Equal, NumpadAdd),
            edge(Minus, NumpadSubtract),
            escape && fresh(Escape),
            fresh(ArrowLeft),
            fresh(ArrowRight),
            fresh(ArrowDown),
            fresh(ArrowUp),
            fresh(Backslash),
        ],
    }
}
fn scene(game: &Game, levels: &Levels) -> Option<MapScene> {
    match game.mode {
        Mode::Level(index) => Some(MapScene::Level {
            revision: game.revision,
            index,
            bounds: levels.0[index].bounds,
        }),
        Mode::Journey => Some(MapScene::Journey {
            revision: game.revision,
        }),
        Mode::Canvas => Some(MapScene::Canvas {
            revision: game.revision,
        }),
        Mode::Hub => None,
    }
}
pub fn context(
    game: Option<&Game>,
    levels: Option<&Levels>,
    motion: &Motion,
    size: Vec2,
    allowed: bool,
    seconds: f32,
) -> Context {
    let scene = game.zip(levels).and_then(|(g, l)| scene(g, l));
    Context {
        scene,
        allowed,
        seconds,
        content: map_view::layout(size, scene),
        player: public_player(motion),
    }
}
pub fn reconcile(
    mut map: ResMut<MapState>,
    game: Res<Game>,
    levels: Res<Levels>,
    motion: Res<Motion>,
) {
    map.reconcile(scene(&game, &levels), public_player(&motion));
}
const PAN_ARROW_SCALE: f32 = 1.25;
const GRID_LINE_WIDTH: f32 = 0.45;
const FINE_GRID: Color = Color::srgb_u8(0xC5, 0xCA, 0xC0);
const RULER_TOP_INSET: f32 = 11.0;
const FULLMAP_FONT_SIZE: f32 = 12.0;
const BASE_RULER_SLOTS: usize = 64;
const FIRST_RULER: usize = 5;
const EXTRA_RULERS: usize = FIRST_RULER + 2 * BASE_RULER_SLOTS;

fn ruler_slot(index: usize) -> (usize, usize) {
    let slot = index - FIRST_RULER;
    if index < EXTRA_RULERS {
        (slot / BASE_RULER_SLOTS, slot % BASE_RULER_SLOTS)
    } else {
        let extra = index - EXTRA_RULERS;
        (extra % 2, BASE_RULER_SLOTS + extra / 2)
    }
}

#[derive(Component)]
pub(crate) enum FullNode {
    Terrain,
    Ink,
    SettledHalo,
    InteriorHalo,
    InteriorInk,
    TipHalo,
    TipInk,
    Dynamic,
    Text(usize),
    FollowHint,
    PanHint,
    PanArrow(Direction),
}
#[derive(Component)]
pub(crate) struct FullmapRoot;

/// Children of the paper inherit its camera offset. Draw in the projection
/// actually painted this frame, including its clip rectangle and integer origin.
#[derive(Component, Default)]
pub(crate) struct FullmapPaper(pub Option<Projection>);

#[derive(Clone, Copy, PartialEq)]
struct DynamicKey {
    attempt: u64,
    projection: Projection,
    player: MapPoint,
    ghost: Option<Position>,
    target: Option<Cell>,
    hub: bool,
    crosshair: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct InkKey {
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    arm: settled_payload_trial::Arm,
    attempt: u64,
    revision: u64,
    projection: Projection,
    tip: Option<(Vec2, Vec2)>,
}
#[derive(Clone, Copy, PartialEq)]
struct SettledKey {
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    arm: settled_payload_trial::Arm,
    attempt: u64,
    revision: u64,
    projection: Projection,
}
#[derive(Clone, Copy, PartialEq)]
struct TipKey {
    attempt: u64,
    projection: Projection,
    tip: Option<(Vec2, Vec2)>,
}

// Keep the original terrain/ink/dynamic indices stable for the legacy oracle.
const SETTLED_HALO: usize = 3;
const TIP_HALO: usize = 4;
const TIP_INK: usize = 5;
const INTERIOR_HALO: usize = 6;
const INTERIOR_INK: usize = 7;
const CACHE_INTERIOR: bool = cfg!(all(
    target_arch = "wasm32",
    feature = "map-layers",
    not(feature = "sampler-live")
));
#[path = "fullmap_interior.rs"]
mod interior;

#[derive(Resource)]
pub struct Layers {
    meshes: Vec<Handle<Mesh>>,
    interior: interior::Interior,
    ruler_slots: [usize; 2],
    terrain_key: Option<(u64, Projection)>,
    grid_style: GridStyle,
    #[cfg(feature = "canvas-grid-trial")]
    compact_grid: bool,
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    settled_payload: settled_payload_trial::Trial,
    ink_key: Option<InkKey>,
    settled_key: Option<SettledKey>,
    #[cfg(not(feature = "sampler-live"))]
    canvas_sampler: crate::ink::canvas::CanvasSampler,
    tip_key: Option<TipKey>,
    settled_segments: usize,
    settled_strokes: usize,
    #[cfg(feature = "sampler-live")]
    live_sampler: crate::ink::sampler_lab::Live,
    dynamic_key: Option<DynamicKey>,
    pub terrain_rebuilds: u64,
    pub ink_rebuilds: u64,
    pub settled_rebuilds: u64,
    #[cfg(all(test, feature = "perf"))]
    pub settled_sampler_calls: u64,
    pub tip_rebuilds: u64,
    pub samples: Vec<f64>,
}
fn nonempty(mut g: Geometry) -> Mesh {
    if g.positions.is_empty() {
        g.square(Vec2::splat(-100_000.0), 0.1, PAPER);
    }
    g.mesh()
}
fn spawn_text(commands: &mut Commands, root: Entity, node: FullNode) -> Entity {
    let anchor = match node {
        FullNode::Text(4) => Anchor::CENTER_RIGHT,
        FullNode::Text(i) if i >= FIRST_RULER => {
            if ruler_slot(i).0 == 0 {
                Anchor::CENTER
            } else {
                Anchor::CENTER_RIGHT
            }
        }
        _ => Anchor::CENTER_LEFT,
    };
    commands
        .spawn((
            node,
            ChildOf(root),
            Text2d::new(""),
            TextFont {
                font_size: FontSize::Px(FULLMAP_FONT_SIZE),
                ..default()
            },
            TextColor(INK),
            anchor,
            Transform::from_scale(Vec3::ZERO),
        ))
        .id()
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    let root = commands
        .spawn((FullmapRoot, Transform::default(), Visibility::Hidden))
        .id();
    let count = if CACHE_INTERIOR {
        8
    } else if cfg!(feature = "map-layers") {
        6
    } else {
        3
    };
    let handles: Vec<_> = (0..count)
        .map(|_| meshes.add(nonempty(Geometry::default())))
        .collect();
    let material = materials.add(Color::WHITE);
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    let mut settled_entities = [Entity::PLACEHOLDER; 2];
    for (i, mesh) in handles.iter().enumerate() {
        let mut node = commands.spawn((
            ChildOf(root),
            match i {
                0 => FullNode::Terrain,
                1 => FullNode::Ink,
                2 => FullNode::Dynamic,
                SETTLED_HALO => FullNode::SettledHalo,
                TIP_HALO => FullNode::TipHalo,
                TIP_INK => FullNode::TipInk,
                INTERIOR_HALO => FullNode::InteriorHalo,
                INTERIOR_INK => FullNode::InteriorInk,
                _ => unreachable!("fixed fullmap layer inventory"),
            },
            Mesh2d(mesh.clone()),
            MeshMaterial2d(material.clone()),
            Transform::default(),
        ));
        if i == 0 {
            node.insert(FullmapPaper::default());
        }
        #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
        match i {
            SETTLED_HALO => settled_entities[0] = node.id(),
            1 => settled_entities[1] = node.id(),
            _ => {}
        }
    }
    let arrow_mesh = meshes.add(art::arrow_mesh());
    let arrow_material = materials.add(INK);
    for direction in Direction::ALL {
        commands.spawn((
            FullNode::PanArrow(direction),
            ChildOf(root),
            Mesh2d(arrow_mesh.clone()),
            MeshMaterial2d(arrow_material.clone()),
            Transform::default(),
        ));
    }
    let follow = spawn_text(commands, root, FullNode::FollowHint);
    art::follow_key(commands, follow, meshes, arrow_material);
    for node in (3..EXTRA_RULERS)
        .map(FullNode::Text)
        .chain([FullNode::PanHint])
    {
        spawn_text(commands, root, node);
    }
    commands.insert_resource(Layers {
        meshes: handles,
        interior: default(),
        ruler_slots: [BASE_RULER_SLOTS; 2],
        terrain_key: None,
        grid_style: GridStyle::Hidden,
        #[cfg(feature = "canvas-grid-trial")]
        compact_grid: false,
        #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
        settled_payload: settled_payload_trial::Trial::new(settled_entities, material, materials),
        ink_key: None,
        settled_key: None,
        #[cfg(not(feature = "sampler-live"))]
        canvas_sampler: default(),
        tip_key: None,
        settled_segments: 0,
        settled_strokes: 0,
        #[cfg(feature = "sampler-live")]
        live_sampler: default(),
        dynamic_key: None,
        terrain_rebuilds: 0,
        ink_rebuilds: 0,
        settled_rebuilds: 0,
        #[cfg(all(test, feature = "perf"))]
        settled_sampler_calls: 0,
        tip_rebuilds: 0,
        samples: Vec::new(),
    });
}
fn grid(p: Projection) -> MapGrid {
    let [low, high] = p.visible();
    let view = View {
        min: p.origin,
        width: (high[0] - low[0] + 1) as usize,
        height: (high[1] - low[1] + 1) as usize,
    };
    MapGrid {
        view,
        pitch: p.pitch,
        origin: p.project(Vec2::new(-0.5, view.height as f32 - 0.5)),
        scroll: Vec2::ZERO,
    }
}
/// Fullmap ink for repeated horizontal prints. Reuse the two layers' storage,
/// falling back to the general clipper whenever a mark approaches an edge.
#[cfg(feature = "doom")]
pub(crate) fn temporary_ink(
    p: Projection,
    segments: &[(Vec2, Vec2)],
    meshes: &mut Assets<Mesh>,
    previous: [&Handle<Mesh>; 2],
) -> [Mesh; 2] {
    use bevy::mesh::{Indices, VertexAttributeValues};
    let grid = grid(p);
    let origin = grid.cell(grid.view.min);
    let width = grid.trace_width();
    let outer = width + TRACE_BORDER;
    let margin = Vec2::splat(outer * 0.5 + 1.0);
    let low = (p.content.min + margin - origin) / grid.pitch;
    let high = (p.content.max - margin - origin) / grid.pitch;
    let mut dots = 0;
    for &(a, b) in segments {
        if a.y != b.y || b.x < a.x || a.cmplt(low).any() || b.cmpgt(high).any() {
            return map_ink::layers(grid, segments, p.content, p.sample_count())
                .0
                .map(nonempty);
        }
        dots += usize::from(a.x == b.x);
    }
    if segments.is_empty() {
        return std::array::from_fn(|_| nonempty(Geometry::default()));
    }
    let vertices = 4 * segments.len() + 12 * dots;
    let triangles = 2 * segments.len() + 12 * dots;
    let mut layers = previous.map(|handle| {
        let Some(mesh) = meshes.get_mut_untracked(handle) else {
            return Geometry::default();
        };
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!()
        };
        let Some(Indices::U32(indices)) = mesh.remove_indices() else {
            unreachable!()
        };
        let Some(VertexAttributeValues::Float32x4(colors)) =
            mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            unreachable!()
        };
        Geometry {
            positions,
            indices,
            colors,
            clip: None,
        }
    });
    // Each layer has the same topology. Size buffers once, then write straight
    // into the next quad or 16-gon without growing vectors per triangle.
    for (g, color) in layers.iter_mut().zip([PAPER, art::BODY_INK]) {
        g.positions.resize(vertices, [0.; 3]);
        g.indices.resize(3 * triangles, 0);
        let color = color.to_linear().to_f32_array();
        g.colors.resize(vertices, color);
        // nonempty() fills both empty layers with a paper-colored quad.
        g.colors[..4].fill(color);
    }
    let circle: [Vec2; 16] =
        std::array::from_fn(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0));
    let radii = [outer * 0.5, width * 0.5];
    let offsets = radii.map(|r| circle.map(|v| v * r));
    let [halo, ink] = &mut layers;
    let mut v = 0usize;
    let mut i = 0usize;
    for &(a, b) in segments {
        let a = origin + a * grid.pitch;
        let b = origin + b * grid.pitch;
        let base = v as u32;
        if a.x != b.x {
            let direction = (b - a).normalize();
            for (g, r) in [(&mut *halo, radii[0]), (&mut *ink, radii[1])] {
                let r = direction.x * r;
                let dst = &mut g.positions[v..v + 4];
                dst[0] = [a.x - r, a.y + r, 0.0];
                dst[1] = [a.x - r, a.y - r, 0.0];
                dst[2] = [b.x + r, b.y - r, 0.0];
                dst[3] = [b.x + r, b.y + r, 0.0];
            }
            ink.indices[i..i + 6].copy_from_slice(&[
                base,
                base + 1,
                base + 2,
                base,
                base + 2,
                base + 3,
            ]);
            i += 6;
            v += 4;
        } else {
            let outer = &mut halo.positions[v..v + 16];
            let inner = &mut ink.positions[v..v + 16];
            // All mesh positions stay at z=0. Translate both copies of
            // the unit dot together; only their xy components change.
            for j in 0..16 {
                outer[j][0] = a.x + offsets[0][j].x;
                outer[j][1] = a.y + offsets[0][j].y;
                inner[j][0] = a.x + offsets[1][j].x;
                inner[j][1] = a.y + offsets[1][j].y;
            }
            // Emit two adjacent triangles at a time, sharing their middle index.
            let mut first = base + 1;
            for pair in ink.indices[i..i + 42].as_chunks_mut::<6>().0 {
                *pair = [base, first, first + 1, base, first + 1, first + 2];
                first += 2;
            }
            i += 42;
            v += 16;
        }
    }
    halo.indices.copy_from_slice(&ink.indices);
    layers.map(Geometry::mesh)
}

/// Cull a distant public tip before narrowing, preserving nearby centerline precision.
fn public_tip(motion: &Motion, p: Projection) -> Option<(Vec2, Vec2)> {
    let tip = motion.trace_tip(motion.cell)?;
    let base = MapPoint::new(motion.cell, Vec2::ZERO);
    let dx = base.cell[0].wrapping_sub(p.origin[0]) as f64;
    let dy = base.cell[1].wrapping_sub(p.origin[1]) as f64;
    let half = p.content.size() / (2.0 * p.pitch);
    let low = p.center - half - Vec2::splat(2.0);
    let high = p.center + half + Vec2::splat(2.0);
    for (axis, offset) in [(0, dx), (1, dy)] {
        let a = offset + tip.0[axis] as f64;
        let b = offset + tip.1[axis] as f64;
        if a.max(b) < low[axis] as f64 || a.min(b) > high[axis] as f64 {
            return None;
        }
    }
    let base = Vec2::new(dx as f32, dy as f32);
    Some((base + tip.0, base + tip.1))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GridStyle {
    Hidden,
    Cells,
    TenCell,
    Major(i64),
}

fn terrain(p: Projection, size: Vec2, terrain: &Terrain, style: GridStyle) -> Geometry {
    let mut g = Geometry::default();
    g.rect(-size * 0.5, size * 0.5, PAPER);
    g.clip = Some(p.content);
    let [low, high] = p.visible();
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            let point = Vec2::new(x as f32, y as f32);
            let min = p.project(point - Vec2::splat(0.5));
            let max = p.project(point + Vec2::splat(0.5));
            let wall = terrain.blocked(offset(p.origin, [x, y]));
            g.rect(min, max, if wall { WALL } else { PAPER });
            if style == GridStyle::Cells {
                g.rect(min, Vec2::new(max.x, min.y + GRID_LINE_WIDTH), GRID);
                g.rect(min, Vec2::new(min.x + GRID_LINE_WIDTH, max.y), GRID);
            }
        }
    }
    if matches!(style, GridStyle::TenCell | GridStyle::Major(_)) {
        grid_strips(&mut g, p, style);
    }
    g
}

fn canvas_terrain(p: Projection, size: Vec2, style: GridStyle) -> Geometry {
    let mut g = Geometry::default();
    g.rect(-size * 0.5, size * 0.5, PAPER);
    if style != GridStyle::Hidden {
        grid_strips(&mut g, p, style);
    }
    g
}

fn grid_strips(g: &mut Geometry, p: Projection, style: GridStyle) {
    // One strip per visible row or column, rather than subdividing every tile.
    let clip = if let Some(d) = p.dimensions {
        p.content.intersect(Rect::from_corners(
            p.project(Vec2::splat(-0.5)),
            p.project(d - Vec2::splat(0.5)),
        ))
    } else {
        p.content
    };
    g.clip = Some(clip);
    let [lo, hi] = p.visible();
    for axis in 0..2 {
        let (first, step) = match style {
            GridStyle::Major(stride) => {
                let phase = (p.origin[axis].rem_euclid(stride) + lo[axis]).rem_euclid(stride);
                (
                    lo[axis] + (stride - phase).rem_euclid(stride),
                    stride as usize,
                )
            }
            _ => (lo[axis], 1),
        };
        for cell in (first..=hi[axis]).step_by(step) {
            let (width, color) = if matches!(style, GridStyle::Major(_)) {
                (0.8_f32.min(p.pitch * 0.2), GRID)
            } else if style == GridStyle::TenCell {
                // Phase the major boundaries in world cells so they stay put when panning.
                let major = (p.origin[axis].rem_euclid(10) + cell).rem_euclid(10) == 0;
                if major {
                    (0.8_f32.min(p.pitch * 0.2), GRID)
                } else {
                    (0.5_f32.min(p.pitch * 0.12), FINE_GRID)
                }
            } else {
                (GRID_LINE_WIDTH, GRID)
            };
            let point = if axis == 0 { Vec2::X } else { Vec2::Y } * (cell as f32 - 0.5);
            let mut min = clip.min;
            let mut max = clip.max;
            min[axis] = p.project(point)[axis];
            max[axis] = min[axis] + width;
            g.rect(min, max, color);
        }
    }
}

fn pointer_vertices(tip: Vec2, d: Vec2) -> [Vec2; 3] {
    [
        tip + d * 4.0,
        tip - d * 5.0 + d.perp() * 4.0,
        tip - d * 5.0 - d.perp() * 4.0,
    ]
}

pub(crate) fn pointer_mesh() -> Mesh {
    let mut g = Geometry::default();
    g.polygon(&pointer_vertices(Vec2::ZERO, Vec2::X), INK);
    g.mesh()
}

pub(crate) fn edge_pointer(content: Rect, q: Vec2) -> Option<(Vec2, Vec2)> {
    let safe = content.inflate(-9.0);
    if safe.width() <= 0.0 || safe.height() <= 0.0 || safe.contains(q) {
        return None;
    }
    let d = q - safe.center();
    let h = safe.size() * 0.5;
    let t = (h.x / d.x.abs().max(0.001)).min(h.y / d.y.abs().max(0.001));
    Some((safe.center() + d * t, d.try_normalize()?))
}

fn marker(g: &mut Geometry, p: Projection, point: Vec2, color: Color, kind: u8) {
    let q = p.project(point);
    if p.content.width() <= 18.0 || p.content.height() <= 18.0 {
        return;
    }
    if let Some((tip, d)) = edge_pointer(p.content, q) {
        g.polygon(&pointer_vertices(tip, d), color);
        return;
    }
    let r = (p.pitch * 0.30).clamp(3.5, 7.0);
    if kind == 0 {
        let points: [Vec2; 16] = std::array::from_fn(|i| {
            q + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0) * r
        });
        g.polygon(&points, color);
        for x in [-0.35, 0.35] {
            g.square(q + Vec2::new(x * r, 0.15 * r), 0.7, PAPER);
        }
    } else {
        g.square(q, r + 1.0, PAPER);
        if kind == 1 {
            g.polygon(
                &[
                    q + Vec2::X * r,
                    q + Vec2::Y * r,
                    q - Vec2::X * r,
                    q - Vec2::Y * r,
                ],
                color,
            );
        } else {
            g.square(q, r, color);
            g.square(q, r * 0.55, PAPER);
        }
    }
}
fn dynamic(
    p: Projection,
    motion: &Motion,
    target: Option<Cell>,
    hub: bool,
    crosshair: bool,
    ghost: Option<Position>,
) -> Geometry {
    let mut g = Geometry {
        clip: Some(p.content),
        ..default()
    };
    let public = public_player(motion);
    let player = p.marker_point(public);
    if crosshair {
        // Crosshair axes are independent: a distant Y must not rescale a nearby X.
        let q = p.project(public.relative(p.origin));
        if q.x >= p.content.min.x - 0.4 && q.x <= p.content.max.x + 0.4 {
            g.rect(
                Vec2::new(q.x - 0.4, p.content.min.y),
                Vec2::new(q.x + 0.4, p.content.max.y),
                AXIS,
            );
        }
        if q.y >= p.content.min.y - 0.4 && q.y <= p.content.max.y + 0.4 {
            g.rect(
                Vec2::new(p.content.min.x, q.y - 0.4),
                Vec2::new(p.content.max.x, q.y + 0.4),
                AXIS,
            );
        }
    }
    if hub {
        marker(
            &mut g,
            p,
            p.marker_point(MapPoint::new(HUB_ENTRY, Vec2::ZERO)),
            INK,
            2,
        );
    }
    if let Some(target) = target {
        marker(
            &mut g,
            p,
            p.marker_point(MapPoint::new(target, Vec2::ZERO)),
            SAGE,
            1,
        );
    }
    if let Some(ghost) = ghost {
        let center = p.project(p.marker_point(MapPoint::new(ghost.cell, ghost.fraction())));
        ghost_marker(&mut g, center, (p.pitch * 0.30).clamp(3.5, 7.0));
    }
    marker(&mut g, p, player, INK, 0);
    g
}
fn paint_ink_layers(
    layers: &mut Layers,
    meshes: &mut Assets<Mesh>,
    motion: &Motion,
    key: InkKey,
    #[cfg(not(feature = "sampler-live"))] canvas: bool,
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    bindings: &mut Query<&mut MeshMaterial2d<ColorMaterial>>,
) -> InkKey {
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    let mut key = key;
    let p = key.projection;
    let settled = SettledKey {
        #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
        arm: key.arm,
        attempt: key.attempt,
        revision: key.revision,
        projection: p,
    };
    if layers.settled_key != Some(settled) {
        let [low, high] = p.visible();
        let sample = || {
            #[cfg(all(test, feature = "perf"))]
            {
                layers.settled_sampler_calls += 1;
            }
            let bounds = [low[0] as i32, high[0] as i32, low[1] as i32, high[1] as i32];
            #[cfg(feature = "sampler-live")]
            return layers
                .live_sampler
                .sample(&motion.ink, p.origin, bounds, key.attempt);
            #[cfg(not(feature = "sampler-live"))]
            if cfg!(target_arch = "wasm32") && canvas {
                layers
                    .canvas_sampler
                    .sample(&motion.ink, key.attempt, p.origin, bounds)
            } else {
                motion.ink.segments(p.origin, bounds)
            }
        };
        #[cfg(feature = "perf")]
        let trace = crate::profile::settled_sample(key.attempt, key.revision, p, sample);
        #[cfg(not(feature = "perf"))]
        let trace = crate::profile::timed(crate::profile::Stage::FullmapSample, sample);
        #[cfg(all(feature = "sampler-experiment", target_arch = "wasm32"))]
        crate::ink::sampler_lab::observe_sample(&motion.ink, key.attempt, p, &trace);
        // Off-grid pen-on dots are separate from the fixed lattice edge/tip
        // allowance, exactly as in both compact ink compositors.
        let strokes = trace.iter().filter(|(a, b)| a != b).count();
        assert!(strokes + usize::from(key.tip.is_some()) <= 32 * p.sample_count() + 1);
        let prepared = crate::profile::timed(crate::profile::Stage::FullmapInk, || {
            #[cfg(feature = "sampler-live")]
            let canvas = false;
            let mut fringe = Vec::new();
            let segments =
                // Bound the two retained segment lists even for an unusually dense viewport.
                if CACHE_INTERIOR && canvas && p.sample_count() > 11_000 && (1024..=65_536).contains(&trace.len()) {
                    if let Some(pair) = layers.interior.split(p, &trace, &mut fringe) {
                        for (i, g) in [INTERIOR_HALO, INTERIOR_INK].into_iter().zip(pair) {
                            *meshes.get_mut(&layers.meshes[i]).unwrap() = crate::profile::built(
                                crate::profile::Stage::FullmapInk,
                                nonempty(g),
                            );
                        }
                    }
                    &fringe
                } else {
                    if layers.interior.active() {
                        layers.interior = default();
                        for i in [INTERIOR_HALO, INTERIOR_INK] {
                            *meshes.get_mut(&layers.meshes[i]).unwrap() = nonempty(default());
                        }
                    }
                    &trace
                };
            let (geometry, _) = map_ink::layers(grid(p), segments, p.content, p.sample_count());
            let built = |mesh| crate::profile::built(crate::profile::Stage::FullmapInk, mesh);
            #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
            {
                let mut pair = layers.settled_payload.prepare(key.arm, geometry);
                pair.meshes = pair.meshes.map(built);
                pair
            }
            #[cfg(not(all(feature = "settled-payload-trial", not(target_arch = "wasm32"))))]
            geometry.map(|g| built(nonempty(g)))
        });
        #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
        let (prepared, settled) = {
            let nodes = bindings
                .get_many_mut(layers.settled_payload.entities)
                .unwrap();
            for (mut node, material) in nodes.into_iter().zip(prepared.materials) {
                node.set_if_neq(MeshMaterial2d(material));
            }
            // Record the actual published arm, not the failed request. Both
            // admission keys agree immediately on fallback, even in Inspect.
            key.arm = prepared.arm;
            (
                prepared.meshes,
                SettledKey {
                    arm: key.arm,
                    ..settled
                },
            )
        };
        let [halo, ink] = prepared;
        *meshes.get_mut(&layers.meshes[SETTLED_HALO]).unwrap() = halo;
        *meshes.get_mut(&layers.meshes[1]).unwrap() = ink;
        layers.settled_key = Some(settled);
        layers.settled_segments = trace.len();
        layers.settled_strokes = strokes;
        layers.settled_rebuilds += 1;
    }
    // One aggregate lattice admission bound, not a fresh allowance per layer.
    assert!(layers.settled_strokes + usize::from(key.tip.is_some()) <= 32 * p.sample_count() + 1);
    let tip = TipKey {
        attempt: key.attempt,
        projection: p,
        tip: key.tip,
    };
    if layers.tip_key != Some(tip) {
        let (halo, ink) = crate::profile::timed(crate::profile::Stage::FullmapTip, || {
            let ([halo, ink], _) =
                map_ink::layers(grid(p), key.tip.as_slice(), p.content, p.sample_count());
            (
                crate::profile::built(crate::profile::Stage::FullmapTip, nonempty(halo)),
                crate::profile::built(crate::profile::Stage::FullmapTip, nonempty(ink)),
            )
        });
        *meshes.get_mut(&layers.meshes[TIP_HALO]).unwrap() = halo;
        *meshes.get_mut(&layers.meshes[TIP_INK]).unwrap() = ink;
        layers.tip_key = Some(tip);
        layers.tip_rebuilds += 1;
    }
    key
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn paint(
    mut commands: Commands,
    (map, overlay): (Res<MapState>, Option<Res<map_view::SheetOverlay>>),
    motion: Res<Motion>,
    chords: Res<crate::DirectionChords>,
    mission: Res<Mission>,
    game: Res<Game>,
    levels: Res<Levels>,
    prefs: Res<Preferences>,
    window: Single<&Window, With<PrimaryWindow>>,
    smoke: Res<smoke::Smoke>,
    mut layers: ResMut<Layers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut nodes: Query<(&FullNode, &mut Transform, Option<&mut Text2d>)>,
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))] mut bindings: Query<
        &mut MeshMaterial2d<ColorMaterial>,
    >,
    root: Single<(Entity, &mut Visibility), With<FullmapRoot>>,
    mut paper: Single<&mut FullmapPaper>,
    #[cfg(target_arch = "wasm32")] text_buffer: Res<crate::buffer::TextBuffer>,
) {
    let _span = crate::profile::span(crate::profile::Stage::Fullmap);
    let start = bevy::platform::time::Instant::now();
    let size = Vec2::new(window.width(), window.height());
    let footer = map_view::footer_layout(size);
    let mut ctx = context(Some(&game), Some(&levels), &motion, size, true, 0.0);
    if prefs.mobile_viewer {
        ctx = ctx.with_mobile_footer(size);
    }
    let projection = map.projection(ctx);
    #[cfg(target_arch = "wasm32")]
    if prefs.mobile_viewer {
        crate::web_view::publish_map(map.active, map.mobile_zoom_availability(ctx));
    }
    if paper.0 != projection {
        #[cfg(not(feature = "sampler-live"))]
        if projection.is_none() || game.mode != Mode::Canvas {
            layers.canvas_sampler = default();
        }
        paper.0 = projection;
    }
    // This runs even when no settled mesh is requested (e.g. fixed Inspect).
    #[cfg(feature = "sampler-live")]
    layers.live_sampler.frame(
        projection.is_some() && map.framing == map_view::Framing::Follow,
        game.revision,
        motion.ink.revision(),
    );
    let camera =
        crate::map_view::display_pose(Some(&map), motion.pose(prefs.motion.reduced())).camera;
    let (root, mut visibility) = root.into_inner();
    visibility.set_if_neq(if projection.is_some() {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    });
    let canvas = game.mode == Mode::Canvas;
    #[cfg(feature = "canvas-grid-trial")]
    let compact = canvas && grid_trial::requested(&prefs);
    #[cfg(not(feature = "canvas-grid-trial"))]
    let compact = canvas;
    let show_guides = !prefs.controls_hidden || prefs.mobile_viewer;
    let stride = projection.map(|p| map_view::ruler_stride(p, ctx.scene));
    let label_stride = stride.filter(|_| show_guides);
    let ruler = projection.zip(label_stride).map(|(p, stride)| {
        let [low, high] = p.visible();
        std::array::from_fn::<_, 2, _>(|axis| {
            let origin = p.origin[axis].wrapping_sub(ctx.player.cell[axis]);
            let first = low[axis]
                + (stride - origin.wrapping_add(low[axis]).rem_euclid(stride)).rem_euclid(stride);
            let count = if first <= high[axis] {
                ((high[axis] - first) / stride + 1) as usize
            } else {
                0
            };
            for slot in layers.ruler_slots[axis]..count {
                spawn_text(
                    &mut commands,
                    root,
                    FullNode::Text(EXTRA_RULERS + 2 * (slot - BASE_RULER_SLOTS) + axis),
                );
            }
            layers.ruler_slots[axis] = layers.ruler_slots[axis].max(count);
            (origin, stride, first, count)
        })
    });
    #[cfg(all(feature = "canvas-grid-trial", target_arch = "wasm32"))]
    grid_trial::publish(compact && projection.is_some());
    if let Some(p) = projection {
        let terrain_key = (game.revision, p);
        // An overlay drawing treats the grid as part of the paper, not the HUD.
        let grid_style = match stride.filter(|_| show_guides || overlay.is_some()) {
            Some(10) => GridStyle::TenCell,
            Some(stride) if stride > 10 => GridStyle::Major(stride),
            Some(_) if p.pitch >= GRID_MIN_PITCH => GridStyle::Cells,
            _ => GridStyle::Hidden,
        };
        let dirty = layers.terrain_key != Some(terrain_key) || layers.grid_style != grid_style;
        #[cfg(feature = "canvas-grid-trial")]
        let dirty = dirty || layers.compact_grid != compact;
        if dirty {
            *meshes.get_mut(&layers.meshes[0]).unwrap() =
                crate::profile::timed(crate::profile::Stage::FullmapTerrain, || {
                    let geometry = if compact {
                        canvas_terrain(p, size, grid_style)
                    } else {
                        terrain(p, size, motion.terrain(), grid_style)
                    };
                    crate::profile::built(crate::profile::Stage::FullmapTerrain, nonempty(geometry))
                });
            #[cfg(feature = "canvas-grid-trial")]
            {
                layers.compact_grid = compact;
            }
            layers.terrain_key = Some(terrain_key);
            layers.grid_style = grid_style;
            layers.terrain_rebuilds += 1;
        }
        let tip = public_tip(&motion, p);
        let ink_key = InkKey {
            #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
            arm: layers.settled_payload.arm(game.mode, &prefs),
            attempt: game.revision,
            revision: motion.ink.revision(),
            projection: p,
            tip,
        };
        if layers.ink_key != Some(ink_key) {
            let ink_key = if cfg!(feature = "map-layers") {
                paint_ink_layers(
                    &mut layers,
                    &mut meshes,
                    &motion,
                    ink_key,
                    #[cfg(not(feature = "sampler-live"))]
                    canvas,
                    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
                    &mut bindings,
                )
            } else {
                let [low, high] = p.visible();
                let mut trace = crate::profile::timed(crate::profile::Stage::FullmapSample, || {
                    motion.ink.segments(
                        p.origin,
                        [low[0] as i32, high[0] as i32, low[1] as i32, high[1] as i32],
                    )
                });
                trace.extend(tip);
                *meshes.get_mut(&layers.meshes[1]).unwrap() =
                    crate::profile::timed(crate::profile::Stage::FullmapInk, || {
                        let (g, _) =
                            compact_trace_sampled(grid(p), &trace, p.content, p.sample_count());
                        crate::profile::built(crate::profile::Stage::FullmapInk, nonempty(g))
                    });
                ink_key
            };
            layers.ink_key = Some(ink_key);
            layers.ink_rebuilds += 1;
        }
        let dynamic_key = DynamicKey {
            attempt: game.revision,
            projection: p,
            player: public_player(&motion),
            ghost: chords.canvas_ghost(&game, &motion),
            target: game.mode.has_mission().then_some(mission.target),
            hub: game.mode == Mode::Journey,
            crosshair: show_guides,
        };
        if layers.dynamic_key != Some(dynamic_key) {
            *meshes.get_mut(&layers.meshes[2]).unwrap() =
                crate::profile::timed(crate::profile::Stage::FullmapDynamic, || {
                    crate::profile::built(
                        crate::profile::Stage::FullmapDynamic,
                        nonempty(dynamic(
                            p,
                            &motion,
                            dynamic_key.target,
                            dynamic_key.hub,
                            dynamic_key.crosshair,
                            dynamic_key.ghost,
                        )),
                    )
                });
            layers.dynamic_key = Some(dynamic_key);
        }
    }
    #[cfg(all(feature = "sampler-live", target_arch = "wasm32"))]
    layers.live_sampler.publish();
    #[cfg(all(feature = "sampler-experiment", target_arch = "wasm32"))]
    crate::ink::sampler_lab::observe_frame(
        game.revision,
        motion.ink.revision(),
        projection.is_some(),
        map.framing,
    );
    #[cfg(feature = "perf")]
    crate::profile::fullmap_view(projection, layers.settled_segments);
    for (node, mut transform, text) in &mut nodes {
        let Some(p) = projection else {
            transform.scale = Vec3::ZERO;
            continue;
        };
        if overlay.is_some()
            && matches!(
                node,
                FullNode::Text(3 | 4)
                    | FullNode::FollowHint
                    | FullNode::PanHint
                    | FullNode::PanArrow(_)
            )
        {
            transform.scale = Vec3::ZERO;
            continue;
        }
        let (position, z, label, visible) = match *node {
            FullNode::Terrain => (Vec2::ZERO, 115.0, String::new(), true),
            FullNode::Ink => (
                Vec2::ZERO,
                if cfg!(feature = "map-layers") {
                    116.2
                } else {
                    116.0
                },
                String::new(),
                true,
            ),
            FullNode::SettledHalo => (Vec2::ZERO, 116.0, String::new(), true),
            FullNode::InteriorHalo | FullNode::InteriorInk => (
                layers.interior.offset,
                if matches!(node, FullNode::InteriorHalo) {
                    116.0
                } else {
                    116.2
                },
                String::new(),
                layers.interior.active(),
            ),
            FullNode::TipHalo => (Vec2::ZERO, 116.1, String::new(), true),
            FullNode::TipInk => (Vec2::ZERO, 116.3, String::new(), true),
            FullNode::Dynamic => (Vec2::ZERO, 117.0, String::new(), true),
            FullNode::PanHint => (footer.pan, 123.0, "/ pan".into(), !prefs.controls_hidden),
            FullNode::FollowHint => (
                footer.follow,
                123.0,
                map.follow_hint().into(),
                !prefs.controls_hidden,
            ),
            FullNode::PanArrow(direction) => {
                let delta = direction.delta();
                transform.translation = (camera + footer.arrows[direction.index()]).extend(123.0);
                transform.rotation = Quat::from_rotation_z(delta.y.atan2(delta.x));
                transform.scale = if prefs.controls_hidden {
                    Vec3::ZERO
                } else {
                    Vec3::splat(PAN_ARROW_SCALE)
                };
                continue;
            }
            FullNode::Text(i) => {
                if !show_guides || (prefs.mobile_viewer && matches!(i, 3 | 4)) {
                    transform.scale = Vec3::ZERO;
                    continue;
                }
                let mut visible = true;
                let (point, label) = match i {
                    3 => (footer.navigation, "- / + zoom".into()),
                    4 => (
                        footer.exit,
                        if game.action_active(HeldAction::Clear) {
                            game.action_hint(HeldAction::Clear)
                        } else {
                            "esc / return to minimap".into()
                        },
                    ),
                    _ => {
                        let (axis, slot) = ruler_slot(i);
                        let (origin_offset, stride, first, count) = ruler.unwrap()[axis];
                        if i >= EXTRA_RULERS && slot >= count {
                            transform.scale = Vec3::ZERO;
                            continue;
                        }
                        // Phase and labels share the public crosshair, including animated fractions.
                        let value = first + slot as i64 * stride;
                        let point = if axis == 0 {
                            Vec2::new(value as f32 + ctx.player.fraction.x, 0.0)
                        } else {
                            Vec2::new(0.0, value as f32 + ctx.player.fraction.y)
                        };
                        let q = p.project(point);
                        visible = slot < count
                            && if axis == 0 {
                                q.x >= p.content.min.x + 8.0 && q.x <= p.content.max.x - 18.0
                            } else {
                                q.y >= p.content.min.y + 6.0 && q.y <= p.content.max.y - 6.0
                            };
                        (
                            if axis == 0 {
                                Vec2::new(q.x, p.content.max.y + RULER_TOP_INSET)
                            } else {
                                Vec2::new(
                                    p.content.min.x
                                        - ruler_side_inset(RULER_TOP_INSET, FULLMAP_FONT_SIZE),
                                    q.y,
                                )
                            },
                            origin_offset.wrapping_add(value).unsigned_abs().to_string(),
                        )
                    }
                };
                (point, 123.0, label, visible)
            }
        };
        let text_scale = if matches!(node, FullNode::Text(3 | 4) | FullNode::FollowHint) {
            ((size.x - 40.0) / (label.chars().count().max(1) as f32 * 6.8)).min(1.0)
        } else {
            1.0
        };
        if let Some(mut text) = text
            && text.0 != label
        {
            text.0 = label;
        }
        transform.translation = (camera + position).extend(z);
        transform.scale = if visible {
            Vec3::splat(text_scale)
        } else {
            Vec3::ZERO
        };
    }
    #[cfg(target_arch = "wasm32")]
    {
        let typed_directions = canvas
            && !game.transitioning()
            && overlay.is_none()
            && !text_buffer.owns_movement(&motion);
        let text_ready = typed_directions && !motion.moving() && !motion.recording();
        crate::web_input::publish_key_scope(
            overlay.is_some(),
            projection.is_some(),
            canvas && !game.transitioning(),
            game.can_return_to_hub() && !game.transitioning(),
            canvas
                && !game.transitioning()
                && !game.can_return_to_hub()
                && !map.active
                && overlay.is_none()
                && !motion.recording()
                && !motion.replaying(),
            typed_directions,
            text_ready,
        );
        crate::web_input::publish_fullmap(
            size,
            ctx.scene
                .zip(projection)
                .filter(|_| window.focused && !game.transitioning() && overlay.is_none()),
        );
    }
    if map.active && smoke.directory.is_some() && layers.samples.len() < 100_000 {
        layers.samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
}

#[cfg(test)]
#[path = "fullmap_render_tests.rs"]
mod tests;
