//! Countable, bounded top-right map. Screen size never changes cell coverage.
#[path = "fullmap.rs"]
pub mod fullmap;
#[path = "map_ink.rs"]
mod map_ink;

use crate::{
    Preferences, art,
    game::{Game, HUB_ENTRY, Mode},
    level::Levels,
    map_view::MapPoint,
    mission::Mission,
    motion::Motion,
    scene,
    world::{Cell, Position, Terrain, offset, relative},
};
use bevy::{
    asset::RenderAssetUsages, mesh::Indices, prelude::*,
    render::render_resource::PrimitiveTopology, sprite::Anchor, text::FontSize,
    window::PrimaryWindow,
};

const LOCAL_CELLS: usize = 19;
const MIN_PANEL_SIDE: f32 = 260.0;
const GRID_PADDING: f32 = 68.0;
const PANEL_LEFT_TRIM: f32 = 12.0;
const GRID_LEFT_INSET: f32 = 34.0 - PANEL_LEFT_TRIM;
const PANEL_RIGHT_TRIM: f32 = 22.0;
const PANEL_BOTTOM_TRIM: f32 = 26.0;
const PANEL_BOTTOM_TRIM_WITH_TARGET: f32 = 14.0;
const PANEL_RIM: f32 = 1.0;
const FOOTER_ROW_SPACING: f32 = 15.0;
const MIN_CELL_SIDE: f32 = 9.0;
// Fit complete level layouts whenever cells remain countable even at the
// smallest panel. Derive this limit independently of the current resize setting,
// so I/O never change coverage. This includes the full 21x15 final shipped map.
const FULL_LEVEL_CELLS: usize = ((MIN_PANEL_SIDE - GRID_PADDING) / MIN_CELL_SIDE) as usize;
const INK: Color = Color::srgb_u8(0x42, 0x49, 0x40);
const SAGE: Color = Color::srgb_u8(0x6A, 0x7B, 0x62);
const WALL: Color = Color::srgb_u8(0x7B, 0x82, 0x79);
const PAPER: Color = Color::srgb_u8(0xD4, 0xD6, 0xD1);
const GRID: Color = Color::srgb_u8(0xB8, 0xBE, 0xB3);
const AXIS: Color = Color::srgb_u8(0x9B, 0xA5, 0x8F);
const TRACE_BORDER: f32 = 1.5;
const RULER_GRID_GAP: f32 = 6.0;
const RULER_DIGIT_DEPTH: f32 = 0.30;
// Optical allowance for the digit's right bearing and rasterized edge.
const RULER_DIGIT_RIGHT_BEARING: f32 = 0.10;

fn ruler_top_inset(font_size: f32) -> f32 {
    RULER_GRID_GAP + RULER_DIGIT_DEPTH * font_size
}

fn ruler_side_inset(top_inset: f32, font_size: f32) -> f32 {
    // Top labels are center-anchored; left labels are right-anchored.
    // Compensate for the digits' vertical extent and right side bearing in Fira Mono.
    top_inset - (RULER_DIGIT_DEPTH + RULER_DIGIT_RIGHT_BEARING) * font_size
}

/// Session-only preference below the five visible size stops. Only a held O
/// enters this stop; a fresh I restores the smallest panel without enlarging it.
pub const HIDDEN_SIZE: i8 = -2;

/// One edge per press; opposite resize keys cancel. Session-only preference.
pub fn resize(size: i8, increase: bool, decrease: bool) -> i8 {
    if size == HIDDEN_SIZE {
        return if increase && !decrease {
            -1
        } else {
            HIDDEN_SIZE
        };
    }
    (size.clamp(-1, 3) + i8::from(increase) - i8::from(decrease)).clamp(-1, 3)
}

fn panel_extent(side: f32, has_target: bool) -> Vec2 {
    let bottom_trim = if has_target {
        PANEL_BOTTOM_TRIM_WITH_TARGET
    } else {
        PANEL_BOTTOM_TRIM
    };
    Vec2::new(
        side - PANEL_LEFT_TRIM - PANEL_RIGHT_TRIM,
        side - bottom_trim,
    )
}

fn grid_reference_side(panel: Rect) -> f32 {
    panel.width() + PANEL_LEFT_TRIM + PANEL_RIGHT_TRIM
}

/// World-camera-relative rectangle, with Y up. Small windows retain their HUD
/// and playfield rather than rendering an unreadably small 19-cell map.
pub fn panel(size: Vec2, setting: i8, mode: Mode) -> Option<Rect> {
    if setting == HIDDEN_SIZE || mode == Mode::Hub {
        return None;
    }
    let side = (300.0 + f32::from(setting.clamp(-1, 3)) * 40.0)
        .min(size.x - 260.0)
        .min(size.y - scene::header_height(size) - scene::footer_height(size) - 24.0);
    let right = size.x * 0.5 - 16.0;
    let top_margin = if right - side + size.x * 0.5 >= 500.0 * scene::ui_scale(size) {
        48.0 * scene::ui_scale(size)
    } else {
        scene::header_height(size) + 8.0
    };
    let top = size.y * 0.5 - top_margin;
    // Only the right-hand menu grows above the normal footer. Leave the camera frame alone.
    let side = if mode == Mode::Canvas {
        let menu = scene::FooterLayout::new(size, mode, true);
        side.min(top - menu.menu_top() - 4.0 + PANEL_BOTTOM_TRIM)
    } else {
        side
    };
    if side < MIN_PANEL_SIDE {
        return None;
    }
    let extent = panel_extent(side, mode.has_mission());
    Some(Rect::from_corners(
        Vec2::new(right - extent.x, top - extent.y),
        Vec2::new(right, top),
    ))
}

/// Reserve the map's right-hand strip without moving any existing HUD elements.
pub fn movement_frame(size: Vec2, rectangle: Option<Rect>) -> (Vec2, Vec2) {
    let (mut frame, mut bias) = scene::movement_frame(size);
    if let Some(rectangle) = rectangle {
        let right = (rectangle.min.x - 80.0).min(frame.x * 0.25);
        let left = (-frame.x * 0.25).min(right - 16.0);
        frame.x = (right - left) * 2.0;
        bias.x = (right + left) * 0.5;
    }
    (frame, bias)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct View {
    min: Cell,
    width: usize,
    height: usize,
}

impl View {
    fn new(player: Cell, bounds: Option<[Cell; 2]>) -> Self {
        if let Some([min, max]) = bounds {
            let width = (max[0] - min[0] + 1) as usize;
            let height = (max[1] - min[1] + 1) as usize;
            if width <= FULL_LEVEL_CELLS && height <= FULL_LEVEL_CELLS {
                return Self { min, width, height };
            }
            let min = std::array::from_fn(|axis| {
                if max[axis] - min[axis] + 1 >= LOCAL_CELLS as i64 {
                    (player[axis] - 9).clamp(min[axis], max[axis] - 18)
                } else {
                    min[axis] - (18 - (max[axis] - min[axis])) / 2
                }
            });
            return Self {
                min,
                width: LOCAL_CELLS,
                height: LOCAL_CELLS,
            };
        }
        Self {
            min: offset(player, [-9, -9]),
            width: LOCAL_CELLS,
            height: LOCAL_CELLS,
        }
    }

    fn following(motion: &Motion, bounds: Option<[Cell; 2]>) -> Self {
        // Integer sampling origin only. MapGrid compensates every rebase with a
        // fractional scroll, so crossing a cell never shifts visible geometry.
        Self::new(motion.nearest_cell(), bounds)
    }

    fn relative(self, cell: Cell) -> [i64; 2] {
        [
            cell[0].wrapping_sub(self.min[0]),
            cell[1].wrapping_sub(self.min[1]),
        ]
    }

    #[cfg(test)]
    fn contains(self, cell: Cell) -> bool {
        let [x, y] = self.relative(cell);
        (0..self.width as i64).contains(&x) && (0..self.height as i64).contains(&y)
    }
}

#[derive(Clone, Copy)]
struct MapGrid {
    view: View,
    pitch: f32,
    origin: Vec2,
    scroll: Vec2,
}

impl MapGrid {
    fn new(view: View, side: f32) -> Self {
        let pitch = (side - GRID_PADDING) / view.width.max(view.height) as f32;
        Self {
            view,
            pitch,
            origin: Vec2::new(
                GRID_LEFT_INSET + ((side - GRID_PADDING) - pitch * view.width as f32) * 0.5,
                -24.0 - ((side - GRID_PADDING) - pitch * view.height as f32) * 0.5,
            ),
            scroll: Vec2::ZERO,
        }
    }

    fn following(motion: &Motion, bounds: Option<[Cell; 2]>, side: f32) -> Self {
        let view = View::following(motion, bounds);
        let mut grid = Self::new(view, side);
        if bounds.is_some_and(|[min, max]| {
            (0..2).all(|axis| max[axis] - min[axis] < FULL_LEVEL_CELLS as i64)
        }) {
            return grid; // Full fixed layouts never pan or crop for animation.
        }
        let focus = public_player(motion).relative(view.min);
        grid.scroll = focus - Vec2::splat(9.0);
        if let Some([min, max]) = bounds {
            for axis in 0..2 {
                if max[axis] - min[axis] + 1 < LOCAL_CELLS as i64 {
                    grid.scroll[axis] = 0.0;
                } else {
                    let low = min[axis].wrapping_sub(view.min[axis]) as f32;
                    let high = max[axis].wrapping_sub(18).wrapping_sub(view.min[axis]) as f32;
                    grid.scroll[axis] = grid.scroll[axis].clamp(low, high);
                }
            }
        }
        grid
    }

    fn cell(self, cell: Cell) -> Vec2 {
        let [x, y] = self.view.relative(cell);
        self.origin
            + (Vec2::new(x as f32 + 0.5, -(self.view.height as f32 - y as f32 - 0.5)) - self.scroll)
                * self.pitch
    }

    fn tile(self, cell: Cell) -> Rect {
        let [x, y] = self.view.relative(cell);
        let corner = |x: i64, y: i64| {
            self.origin
                + (Vec2::new(x as f32, y as f32 - self.view.height as f32) - self.scroll)
                    * self.pitch
        };
        // Adjacent tiles calculate the same shared boundary, rather than deriving
        // it from separately rounded centers and half-widths (which leaves seams).
        Rect::from_corners(corner(x, y), corner(x + 1, y + 1))
    }

    fn rectangle(self) -> Rect {
        Rect::from_corners(
            self.origin - Vec2::Y * self.view.height as f32 * self.pitch,
            self.origin + Vec2::X * self.view.width as f32 * self.pitch,
        )
    }

    fn trace_width(self) -> f32 {
        (self.pitch * 0.18).clamp(2.0, 2.8)
    }

    fn ruler_font(self) -> f32 {
        (self.pitch * 0.62).clamp(8.0, 12.0)
    }

    fn point(self, player: MapPoint) -> Vec2 {
        self.cell(player.cell) + player.fraction * self.pitch
    }

    /// Signed integer offsets phased to the public rendered endpoint, not the
    /// settled source cell or a viewport-center fiction. All local math stays
    /// bounded even when logical world coordinates wrap or exceed f32 precision.
    fn ruler_tick(self, player: MapPoint, axis: usize, slot: usize) -> (i64, f32) {
        let point = self.point(player)[axis];
        let first = ((self.rectangle().min[axis] - point) / self.pitch).ceil() as i64;
        let value = first + slot as i64;
        (value, point + value as f32 * self.pitch)
    }

    /// Use the tighter horizontal label spacing for both axes, without changing the grid.
    /// Phase to multiples of this stride so zero always remains available.
    /// Reserve the original signed width to keep the tick spacing unchanged.
    fn ruler_step(self, player: MapPoint) -> i64 {
        let (first, _) = self.ruler_tick(player, 0, 0);
        let (last, _) = self.ruler_tick(player, 0, self.view.width);
        let characters = first.to_string().len().max(last.to_string().len()) as f32;
        ((characters * self.ruler_font() * 0.6 + 1.0) / self.pitch)
            .ceil()
            .max(1.0) as i64
    }

    fn edge(self, target: Cell) -> (Vec2, f32) {
        let center = self.origin
            + Vec2::new(self.view.width as f32, -(self.view.height as f32)) * self.pitch * 0.5;
        let delta = self.cell(target) - center;
        let half = Vec2::new(self.view.width as f32, self.view.height as f32) * self.pitch * 0.5
            - Vec2::splat(5.0);
        let t = (half.x / delta.x.abs().max(0.001)).min(half.y / delta.y.abs().max(0.001));
        (center + delta * t, delta.y.atan2(delta.x))
    }
}

/// Shared normal/fullmap public endpoint. Private None calculation is never
/// consulted, and animated fractions are normalized before projection/rebasing.
pub(crate) fn public_player(motion: &Motion) -> MapPoint {
    motion.public_travel(motion.cell).map_or_else(
        || {
            MapPoint::new(
                motion.exact_position().cell,
                motion.exact_position().fraction(),
            )
        },
        |(_, end)| MapPoint::new(motion.cell, end),
    )
}

#[derive(Component, Clone, Copy)]
pub(crate) enum Node {
    Canvas,
    X(usize),
    Y(usize),
    Hint,
    Target,
}

#[derive(PartialEq)]
struct CacheKey {
    scene: u64,
    ink: u64,
    player: Position,
    public_point: MapPoint,
    ghost: Option<Position>,
    target: Option<Cell>,
    hub: bool,
    view: View,
    side: f32,
    scroll: Vec2,
    tip: Option<(Vec2, Vec2)>,
}

#[derive(Resource)]
pub struct Canvas {
    mesh: Handle<Mesh>,
    cached: Option<CacheKey>,
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    // Even the initially hidden hub canvas needs a valid GPU allocation. An
    // empty vertex/index buffer can trigger Bevy's slab-allocator diagnostics.
    let mut placeholder = Geometry::default();
    placeholder.square(Vec2::ZERO, 0.5, PAPER);
    let mesh = meshes.add(placeholder.mesh());
    commands.spawn((
        Node::Canvas,
        Mesh2d(mesh.clone()),
        MeshMaterial2d(materials.add(Color::WHITE)),
        Transform::default(),
    ));
    for node in (0..FULL_LEVEL_CELLS)
        .flat_map(|i| [Node::X(i), Node::Y(i)])
        .chain([Node::Hint, Node::Target])
    {
        commands.spawn((
            node,
            Text2d::new(""),
            TextFont {
                font_size: FontSize::Px(10.0),
                ..default()
            },
            TextColor(INK),
            match node {
                Node::X(_) => Anchor::CENTER,
                Node::Y(_) => Anchor::CENTER_RIGHT,
                _ => Anchor::CENTER_LEFT,
            },
            Transform::default(),
        ));
    }
    commands.insert_resource(Canvas { mesh, cached: None });
}

#[derive(Default)]
struct Geometry {
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
    clip: Option<Rect>,
}

impl Geometry {
    fn polygon(&mut self, points: &[Vec2], color: Color) {
        let clipped = self
            .clip
            .filter(|rect| points.iter().any(|p| !rect.contains(*p)))
            .map(|rect| clip_polygon(points, rect));
        let points = clipped.as_deref().unwrap_or(points);
        if points.len() < 3 {
            return;
        }
        let start = self.positions.len() as u32;
        self.positions
            .extend(points.iter().map(|p| [p.x, p.y, 0.0]));
        self.colors.extend(std::iter::repeat_n(
            color.to_linear().to_f32_array(),
            points.len(),
        ));
        for i in 1..points.len() - 1 {
            self.indices
                .extend([start, start + i as u32, start + i as u32 + 1]);
        }
    }

    fn rect(&mut self, min: Vec2, max: Vec2, color: Color) {
        self.polygon(
            &[min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)],
            color,
        );
    }

    fn square(&mut self, center: Vec2, half: f32, color: Color) {
        self.rect(
            center - Vec2::splat(half),
            center + Vec2::splat(half),
            color,
        );
    }

    fn line(&mut self, a: Vec2, b: Vec2, width: f32, color: Color) {
        let radius = width * 0.5;
        if let Some(direction) = (b - a).try_normalize() {
            let normal = direction.perp() * radius;
            self.polygon(&[a + normal, a - normal, b - normal, b + normal], color);
        }
        // Rounded joins and caps stay small and readable at every map size.
        for center in [a, b] {
            let points: Vec<_> = (0..8)
                .map(|i| center + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 8.0) * radius)
                .collect();
            self.polygon(&points, color);
        }
    }

    fn mesh(self) -> Mesh {
        let count = self.positions.len();
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices));
        // These maps use vertex color and an untextured material. Bevy specializes
        // its shader inputs from attributes actually present in each mesh.
        if cfg!(feature = "map-layers") {
            mesh
        } else {
            mesh.with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; count])
                .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
        }
    }
}

/// Convex glyphs and edge tiles must stop at the fixed grid viewport while their
/// cell centers translate continuously, including partially visible neighbors.
pub(crate) fn clip_polygon(points: &[Vec2], rect: Rect) -> Vec<Vec2> {
    let mut polygon = points.to_vec();
    for (axis, boundary, minimum) in [
        (0, rect.min.x, true),
        (0, rect.max.x, false),
        (1, rect.min.y, true),
        (1, rect.max.y, false),
    ] {
        let mut clipped = Vec::new();
        for i in 0..polygon.len() {
            let current = polygon[i];
            let previous = polygon[(i + polygon.len() - 1) % polygon.len()];
            let inside = |p: Vec2| {
                if minimum {
                    p[axis] >= boundary
                } else {
                    p[axis] <= boundary
                }
            };
            if inside(previous) != inside(current) {
                let t = (boundary - previous[axis]) / (current[axis] - previous[axis]);
                clipped.push(previous.lerp(current, t));
            }
            if inside(current) {
                clipped.push(current);
            }
        }
        polygon = clipped;
    }
    polygon
}

/// Clip the centerline before stroking it. The half-width inset keeps the whole
/// thin line inside the grid, even for a boost stretching far past its edges.
fn clip_segment(a: Vec2, b: Vec2, rect: Rect) -> Option<(Vec2, Vec2)> {
    let delta = b - a;
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        if delta[axis].abs() <= f32::EPSILON {
            if a[axis] < rect.min[axis] || a[axis] > rect.max[axis] {
                return None;
            }
        } else {
            let first = (rect.min[axis] - a[axis]) / delta[axis];
            let last = (rect.max[axis] - a[axis]) / delta[axis];
            enter = enter.max(first.min(last));
            leave = leave.min(first.max(last));
            if enter > leave {
                return None;
            }
        }
    }
    Some((a + delta * enter, a + delta * leave))
}

fn draw_trace(g: &mut Geometry, grid: MapGrid, segments: &[(Vec2, Vec2)]) {
    let width = grid.trace_width();
    let outer_width = width + TRACE_BORDER;
    let rect = grid.rectangle();
    let safe = Rect::from_corners(
        rect.min + Vec2::splat(outer_width * 0.5),
        rect.max - Vec2::splat(outer_width * 0.5),
    );
    let origin = grid.cell(grid.view.min);
    let clipped: Vec<_> = segments
        .iter()
        .filter_map(|&(a, b)| clip_segment(origin + a * grid.pitch, origin + b * grid.pitch, safe))
        .collect();
    // Separate ink from coordinate/grid lines with a narrow paper-colored halo.
    // Draw every halo first, so corners and crossings cannot erase another leg.
    for (width, color) in [(outer_width, PAPER), (width, art::BODY_INK)] {
        for &(a, b) in &clipped {
            g.line(a, b, width, color);
        }
    }
}

// The same pale rim and faceless silhouette as the Canvas ghost, at map scale.
fn ghost_marker(g: &mut Geometry, center: Vec2, radius: f32) {
    for (r, color) in [(radius + 1.0, PAPER), (radius, INK.with_alpha(0.45))] {
        let points: [Vec2; 16] = std::array::from_fn(|i| {
            center + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0) * r
        });
        g.polygon(&points, color);
    }
}

#[cfg(test)]
fn map_mesh(
    grid: MapGrid,
    side: f32,
    target: impl Into<Option<Cell>>,
    hub: bool,
    terrain: &Terrain,
    trace: &[(Vec2, Vec2)],
    marker: Vec2,
) -> Mesh {
    map_mesh_with_ghost(grid, side, target, hub, terrain, trace, marker, None)
}

#[allow(clippy::too_many_arguments)]
fn map_mesh_with_ghost(
    grid: MapGrid,
    side: f32,
    target: impl Into<Option<Cell>>,
    hub: bool,
    terrain: &Terrain,
    trace: &[(Vec2, Vec2)],
    marker: Vec2,
    ghost: Option<Position>,
) -> Mesh {
    let target = target.into();
    let mut g = Geometry::default();
    let panel_size = panel_extent(side, target.is_some());
    g.rect(
        Vec2::new(0.0, -panel_size.y),
        Vec2::new(panel_size.x, 0.0),
        GRID,
    );
    g.rect(
        Vec2::new(PANEL_RIM, -panel_size.y + PANEL_RIM),
        Vec2::new(panel_size.x - PANEL_RIM, -PANEL_RIM),
        PAPER,
    );
    let viewport = grid.rectangle();
    g.clip = Some(viewport);
    if terrain.is_empty_layout() {
        // The panel already supplies the paper. On an empty map the half-pixel
        // insets of adjacent tiles leave one grid line centered on their edge.
        for (axis, cells) in [grid.view.width, grid.view.height].into_iter().enumerate() {
            for i in -1..=cells as i64 + 1 {
                let mut delta = [0, 0];
                delta[axis] = i;
                let edge = grid.tile(offset(grid.view.min, delta)).min[axis];
                let (mut lo, mut hi) = (viewport.min, viewport.max);
                lo[axis] = lo[axis].max(edge - 0.5);
                hi[axis] = hi[axis].min(edge + 0.5);
                if lo[axis] < hi[axis] {
                    g.rect(lo, hi, GRID);
                }
            }
        }
    } else {
        // One neighboring cell on each edge fills the viewport through fractional
        // scrolling. Clipping keeps those tiles out of rulers, footer and panel rim.
        for x in -1..=grid.view.width as i64 {
            for y in -1..=grid.view.height as i64 {
                let cell = offset(grid.view.min, [x, y]);
                let tile = grid.tile(cell);
                g.rect(tile.min, tile.max, GRID);
                g.rect(
                    tile.min + Vec2::splat(0.5),
                    tile.max - Vec2::splat(0.5),
                    if terrain.blocked(cell) { WALL } else { PAPER },
                );
            }
        }
    }
    let p = grid.cell(grid.view.min) + marker * grid.pitch;
    let bottom = grid.origin.y - grid.pitch * grid.view.height as f32;
    let right = grid.origin.x + grid.pitch * grid.view.width as f32;
    // Crosshair and marker use the same public tip, including during animation
    // and half-cell motion. Clip each axis independently at the map boundary.
    if (grid.origin.x..=right).contains(&p.x) {
        g.rect(
            Vec2::new(p.x - 0.5, bottom),
            Vec2::new(p.x + 0.5, grid.origin.y),
            AXIS,
        );
    }
    if (bottom..=grid.origin.y).contains(&p.y) {
        g.rect(
            Vec2::new(grid.origin.x, p.y - 0.5),
            Vec2::new(right, p.y + 0.5),
            AXIS,
        );
    }
    // Keep the traveled path distinct from coordinates, below location markers.
    draw_trace(&mut g, grid, trace);
    if hub && grid.rectangle().contains(grid.cell(HUB_ENTRY)) {
        let hub = grid.cell(HUB_ENTRY);
        g.square(hub, grid.pitch * 0.43, INK);
        g.square(hub, grid.pitch * 0.43 - 1.0, PAPER);
        let half = Vec2::new(0.16, 0.25) * grid.pitch;
        g.rect(hub - half, hub + half, INK);
        g.rect(hub - half + Vec2::ONE, hub + half - Vec2::ONE, PAPER);
    }
    if let Some(target) = target {
        if grid.rectangle().contains(grid.cell(target)) {
            let t = grid.cell(target);
            g.square(t, grid.pitch * 0.43, SAGE);
            g.square(t, grid.pitch * 0.43 - 1.5, PAPER);
            let r = grid.pitch * 0.17;
            g.polygon(
                &[
                    t + Vec2::X * r,
                    t + Vec2::Y * r,
                    t - Vec2::X * r,
                    t - Vec2::Y * r,
                ],
                SAGE,
            );
        } else {
            let (tip, angle) = grid.edge(target);
            let direction = Vec2::from_angle(angle);
            let across = direction.perp();
            g.polygon(
                &[
                    tip + direction * 4.0,
                    tip - direction * 5.0 + across * 4.0,
                    tip - direction * 5.0 - across * 4.0,
                ],
                SAGE,
            );
        }
    }
    // The growing line, crosshair and live marker share this public endpoint.
    let r = (grid.pitch * 0.27).clamp(3.0, 7.0);
    if let Some(ghost) = ghost {
        let center = grid.point(MapPoint::new(ghost.cell, ghost.fraction()));
        if viewport.inflate(r + 1.0).contains(center) {
            ghost_marker(&mut g, center, r);
        }
    }
    let points: Vec<_> = (0..16)
        .map(|i| p + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0) * r)
        .collect();
    g.polygon(&points, INK);
    for dx in [-0.35, 0.35] {
        g.square(p + Vec2::new(dx * r, r * 0.15), (r * 0.15).max(0.6), PAPER);
    }
    g.mesh()
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    motion: Res<Motion>,
    chords: Res<crate::DirectionChords>,
    mission: Res<Mission>,
    game: Res<Game>,
    levels: Res<Levels>,
    prefs: Res<Preferences>,
    window: Single<&Window, With<PrimaryWindow>>,
    fullmap: Res<crate::map_view::MapState>,
    mut canvas: ResMut<Canvas>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut nodes: Query<(
        &Node,
        &mut Transform,
        Option<&mut Text2d>,
        Option<&mut TextFont>,
    )>,
) {
    let _span = crate::profile::span(crate::profile::Stage::Minimap);
    let size = Vec2::new(window.width(), window.height());
    let rectangle = (!fullmap.active)
        .then(|| panel(size, prefs.minimap_size, game.mode))
        .flatten();
    let bounds = if let Mode::Level(index) = game.mode {
        Some(levels.0[index].bounds)
    } else {
        None
    };
    let side = rectangle.map_or(300.0, grid_reference_side);
    let player = public_player(&motion);
    let grid = MapGrid::following(&motion, bounds, side);
    let view = grid.view;
    if rectangle.is_some() {
        let tip = motion.trace_tip(view.min);
        let key = CacheKey {
            scene: game.revision,
            ink: motion.ink.revision(),
            player: motion.position(),
            public_point: player,
            ghost: chords.canvas_ghost(&game, &motion),
            target: game.mode.has_mission().then_some(mission.target),
            hub: game.mode == Mode::Journey,
            view,
            side,
            scroll: grid.scroll,
            tip,
        };
        if canvas.cached.as_ref() != Some(&key) {
            let mut trace = motion
                .ink
                .segments(view.min, [-1, view.width as i32, -1, view.height as i32]);
            trace.extend(tip);
            *meshes.get_mut(&canvas.mesh).expect("minimap mesh") = crate::profile::built(
                crate::profile::Stage::Minimap,
                map_mesh_with_ghost(
                    grid,
                    side,
                    key.target,
                    key.hub,
                    motion.terrain(),
                    &trace,
                    player.relative(view.min),
                    key.ghost,
                ),
            );
            canvas.cached = Some(key);
        }
    }
    let pose = crate::map_view::display_pose(Some(&fullmap), motion.pose(prefs.motion.reduced()));
    let camera_scale = fullmap.canvas_scale();
    let font_size = grid.ruler_font();
    let top_inset = ruler_top_inset(font_size);
    let ruler_step = grid.ruler_step(player);
    let footer_middle = rectangle.map_or(0.0, |r| {
        (grid.rectangle().min.y - r.height() + PANEL_RIM) * 0.5
    });
    let footer_half_spacing = if game.mode.has_mission() {
        FOOTER_ROW_SPACING * 0.5
    } else {
        0.0
    };
    for (node, mut transform, text, font) in &mut nodes {
        let Some(rectangle) = rectangle else {
            if transform.scale != Vec3::ZERO {
                transform.scale = Vec3::ZERO;
            }
            continue;
        };
        let (point, label, visible) = match *node {
            Node::Canvas => (Vec2::ZERO, String::new(), true),
            Node::X(i) => {
                let (value, x) = grid.ruler_tick(player, 0, i);
                let label = value.unsigned_abs().to_string();
                let half = (label.len() + usize::from(value < 0)) as f32 * font_size * 0.3;
                (
                    Vec2::new(x, grid.origin.y + top_inset),
                    label,
                    x >= grid.rectangle().min.x + half
                        && x <= grid.rectangle().max.x - half
                        && value.rem_euclid(ruler_step) == 0,
                )
            }
            Node::Y(i) => {
                let (value, y) = grid.ruler_tick(player, 1, i);
                let label = value.unsigned_abs().to_string();
                let half = font_size * 0.5;
                (
                    Vec2::new(grid.origin.x - ruler_side_inset(top_inset, font_size), y),
                    label,
                    y >= grid.rectangle().min.y + half
                        && y <= grid.rectangle().max.y - half
                        && value.rem_euclid(ruler_step) == 0,
                )
            }
            Node::Hint => (
                Vec2::new(12.0, footer_middle - footer_half_spacing),
                fullmap.normal_hint(prefs.minimap_size),
                !prefs.controls_hidden,
            ),
            Node::Target => {
                let signed = |axis| {
                    let label = motion.position().offset_label(mission.target, axis);
                    if label.starts_with('-') {
                        label
                    } else {
                        format!("+{label}")
                    }
                };
                let dx = signed(0);
                let dy = signed(1);
                (
                    Vec2::new(12.0, footer_middle + footer_half_spacing),
                    format!("offset {dx}:{dy} cells"),
                    !prefs.controls_hidden && game.mode.has_mission(),
                )
            }
        };
        if let Some(mut text) = text
            && text.0 != label
        {
            text.0 = label;
        }
        if let Some(mut font) = font {
            let size = FontSize::Px(if matches!(node, Node::Hint | Node::Target) {
                10.0
            } else {
                font_size
            });
            // A mutable write invalidates Bevy's text layout even at the same size.
            if font.font_size != size {
                font.font_size = size;
            }
        }
        let translation = (pose.camera
            + (Vec2::new(rectangle.min.x, rectangle.max.y) + point) * camera_scale)
            .extend(if matches!(node, Node::Canvas) {
                110.0
            } else {
                111.0
            });
        let scale = if visible {
            Vec3::splat(camera_scale)
        } else {
            Vec3::ZERO
        };
        if transform.translation != translation || transform.scale != scale {
            transform.translation = translation;
            transform.scale = scale;
        }
    }
}

/// Real-window assertion used only by the opt-in ink/minimap smoke runner.
/// Sampling the glyph fill (not the similarly placed trail) catches a marker
/// stuck at the logical source even when line geometry itself is correct.
pub(crate) fn verify_marker_pixels(
    image: &Image,
    size: Vec2,
    motion: &Motion,
    game: &Game,
    levels: &Levels,
    prefs: &Preferences,
    target: Cell,
) {
    assert_ne!(game.mode, Mode::Hub);
    let panel = panel(size, prefs.minimap_size, game.mode).expect("minimap smoke panel");
    let bounds = if let Mode::Level(index) = game.mode {
        Some(levels.0[index].bounds)
    } else {
        None
    };
    let grid = MapGrid::following(motion, bounds, grid_reference_side(panel));
    let marker = motion.public_travel(grid.view.min).map_or_else(
        || relative(motion.cell, grid.view.min) + motion.exact_position().fraction(),
        |(_, end)| end,
    );
    let center = grid.cell(grid.view.min) + marker * grid.pitch;
    let radius = (grid.pitch * 0.27).clamp(3.0, 7.0);
    assert!(
        (center - Vec2::splat(radius))
            .cmpge(grid.rectangle().min)
            .all()
    );
    assert!(
        (center + Vec2::splat(radius))
            .cmple(grid.rectangle().max)
            .all()
    );
    let sample = |point: Vec2| {
        let point = Vec2::new(panel.min.x, panel.max.y) + point;
        let p = (Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y)
            * image.size().as_vec2()
            / size)
            .as_uvec2();
        image
            .get_color_at(p.x, p.y)
            .expect("minimap readback pixel")
            .to_srgba()
            .to_u8_array()
    };
    let pixel = sample(center - Vec2::Y * radius * 0.45);
    assert_eq!(pixel[3], 255, "blank minimap marker readback");
    let ink = INK.to_srgba().to_u8_array();
    assert!(
        (0..3).all(|i| pixel[i].abs_diff(ink[i]) <= 4),
        "mini-Vimmer is not at the growing trail endpoint: expected {ink:?}, got {pixel:?}, marker {marker:?}"
    );
    // A marker alone can look synchronized while the one-pixel crosshair uses
    // an old landing. Probe both public-tip axes away from the face; enough
    // exposed samples must remain even where one half is covered by the trail.
    let axis_color = AXIS.to_srgba().to_u8_array();
    for axis in 0..2 {
        let tangent = 1 - axis;
        let rect = grid.rectangle();
        let mut matched = 0;
        for i in 0..64 {
            let mut point = center;
            point[tangent] = rect.min[tangent]
                + grid.pitch
                + (rect.size()[tangent] - 2.0 * grid.pitch) * (i as f32 + 0.5) / 64.0;
            if (-2..=2).any(|offset| {
                let mut probe = point;
                probe[axis] += offset as f32 * 0.25;
                let pixel = sample(probe);
                pixel[3] == 255 && (0..3).all(|i| pixel[i].abs_diff(axis_color[i]) <= 4)
            }) {
                matched += 1;
            }
        }
        assert!(
            matched >= 4,
            "minimap crosshair does not share the rendered marker: axis={axis}, matched={matched}/64"
        );
    }
    // A moving target frame is a world-space landmark: unlike the centered
    // player, its readback detects stale grid geometry or a snapped camera.
    let target = grid.cell(target);
    let probe = target - Vec2::X * (grid.pitch * 0.43 - 0.75);
    if game.mode.has_mission()
        && grid.rectangle().contains(target)
        && grid.rectangle().contains(probe)
        && probe.distance(center) > radius + 0.5
    {
        let pixel = sample(probe);
        let sage = SAGE.to_srgba().to_u8_array();
        assert!(
            (0..3).all(|i| pixel[i].abs_diff(sage[i]) <= 4),
            "minimap target did not pan with current motion: expected {sage:?}, got {pixel:?}"
        );
    }
}

#[derive(Default, Debug, PartialEq, Eq)]
struct CompactStrokeStats {
    input: usize,
    clipped: usize,
    strips: usize,
    circles: usize,
    invalid_viewport: bool,
}

// Fullmap-only compact strokes; normal minimap/world keep rounded rendering.
fn compact_polygon(g: &mut Geometry, points: &[Vec2], color: [f32; 4], rect: Rect) {
    fn emit(g: &mut Geometry, points: &[Vec2], color: [f32; 4]) {
        if points.len() < 3 {
            return;
        }
        let start = u32::try_from(g.positions.len()).unwrap();
        g.positions.extend(points.iter().map(|p| [p.x, p.y, 0.0]));
        g.colors.extend(std::iter::repeat_n(color, points.len()));
        for i in 1..points.len() - 1 {
            g.indices
                .extend([start, start + i as u32, start + i as u32 + 1]);
        }
    }
    if points.iter().all(|p| rect.contains(*p)) {
        emit(g, points, color);
        return;
    }
    // A clipped quad has <=8 vertices; a clipped 16-gon has <=20.
    // Stack scratch avoids per-edge cap/clipping allocation.
    let mut polygon = [Vec2::ZERO; 24];
    polygon[..points.len()].copy_from_slice(points);
    let mut count = points.len();
    for (axis, boundary, minimum) in [
        (0, rect.min.x, true),
        (0, rect.max.x, false),
        (1, rect.min.y, true),
        (1, rect.max.y, false),
    ] {
        let mut clipped = [Vec2::ZERO; 24];
        let mut length = 0;
        for i in 0..count {
            let current = polygon[i];
            let previous = polygon[(i + count - 1) % count];
            let inside = |p: Vec2| {
                if minimum {
                    p[axis] >= boundary
                } else {
                    p[axis] <= boundary
                }
            };
            if inside(previous) != inside(current) {
                let t = (boundary - previous[axis]) / (current[axis] - previous[axis]);
                clipped[length] = previous.lerp(current, t);
                clipped[length][axis] = boundary;
                length += 1;
            }
            if inside(current) {
                clipped[length] = current;
                length += 1;
            }
        }
        polygon = clipped;
        count = length;
    }
    emit(g, &polygon[..count], color);
}

#[cfg(test)]
fn compact_trace(
    grid: MapGrid,
    segments: &[(Vec2, Vec2)],
    rect: Rect,
) -> (Geometry, CompactStrokeStats) {
    compact_trace_sampled(
        grid,
        segments,
        rect,
        (grid.view.width + 2) * (grid.view.height + 2),
    )
}

fn compact_trace_sampled(
    grid: MapGrid,
    segments: &[(Vec2, Vec2)],
    rect: Rect,
    q: usize,
) -> (Geometry, CompactStrokeStats) {
    assert!(q >= grid.view.width * grid.view.height);
    assert!(
        segments.iter().filter(|(a, b)| a != b).count() <= 32 * q + 1,
        "finite sampled-lattice edge/tip bound (explicit dots are separate)"
    );
    let mut stats = CompactStrokeStats {
        input: segments.len(),
        ..default()
    };
    let width = grid.trace_width();
    let outer = width + TRACE_BORDER;
    if !grid.pitch.is_finite()
        || grid.pitch <= 0.0
        || rect.width() <= outer
        || rect.height() <= outer
    {
        stats.invalid_viewport = true;
        stats.clipped = segments.len();
        return (Geometry::default(), stats);
    }
    let safe = Rect::from_corners(
        rect.min + Vec2::splat(outer * 0.5),
        rect.max - Vec2::splat(outer * 0.5),
    );
    let origin = grid.cell(grid.view.min);
    let mut clipped = Vec::with_capacity(segments.len());
    for &(a, b) in segments {
        if let Some((a, b)) = clip_segment(origin + a * grid.pitch, origin + b * grid.pitch, safe) {
            let direction = (b - a).try_normalize();
            if direction.is_some() {
                stats.strips += 1;
            } else {
                stats.circles += 1;
            }
            clipped.push((a, b, direction));
        } else {
            stats.clipped += 1;
        }
    }
    // Reserve ordinary output from actual sampled count, not lifetime moves.
    // Clipped strips need at most 16 vertices across both passes; clipped
    // circular degenerates at most 40. Growth is transient, never retained.
    let mut g = Geometry {
        positions: Vec::with_capacity(segments.len() * 8 + 32),
        colors: Vec::with_capacity(segments.len() * 8 + 32),
        indices: Vec::with_capacity(segments.len() * 12 + 84),
        clip: None,
    };
    let circle: [Vec2; 16] =
        std::array::from_fn(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0));
    for (width, color) in [
        (outer, PAPER.to_linear().to_f32_array()),
        (width, art::BODY_INK.to_linear().to_f32_array()),
    ] {
        let radius = width * 0.5;
        for &(a, b, direction) in &clipped {
            if let Some(direction) = direction {
                let along = direction * radius;
                let normal = direction.perp() * radius;
                compact_polygon(
                    &mut g,
                    &[
                        a - along + normal,
                        a - along - normal,
                        b + along - normal,
                        b + along + normal,
                    ],
                    color,
                    rect,
                );
            } else {
                let points = circle.map(|p| a + p * radius);
                compact_polygon(&mut g, &points, color, rect);
            }
        }
    }
    assert_eq!(stats.input, stats.clipped + stats.strips + stats.circles);
    assert!(g.positions.len() <= segments.len() * 40 + 40);
    (g, stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ghost")]
    #[test]
    fn minimap_cycle_ghost_moves_without_changing_the_player_or_ink() {
        use crate::tests::{mode_app, start_recording, tap};
        let mut app = crate::covered_render_tests::with_rendering(mode_app(Mode::Canvas));
        start_recording(&mut app);
        let key = |app: &App| {
            app.world()
                .resource::<Canvas>()
                .cached
                .as_ref()
                .unwrap()
                .ghost
        };
        assert_eq!(key(&app), Some(Position::whole([0, 0])));
        tap(&mut app, &[KeyCode::KeyL]);
        assert_eq!(key(&app), Some(Position::whole([1, 0])));
        let canvas = app.world().resource::<Canvas>();
        let cache = canvas.cached.as_ref().unwrap();
        assert_eq!(cache.player, Position::whole([0, 0]));
        let mesh = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&canvas.mesh)
            .unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) =
            mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("map colors")
        };
        assert!(colors.contains(&INK.with_alpha(0.45).to_linear().to_f32_array()));
        tap(&mut app, &[KeyCode::KeyC]);
        assert_eq!(key(&app), None);
    }

    #[test]
    fn held_clear_invalidates_normal_map_ink_without_resetting_the_scene_or_marker() {
        use crate::tests::{advance, mode_app};
        let mut app = mode_app(Mode::Canvas);
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            )
            .add_systems(Update, paint.after(crate::game::update));
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [3, 3]);
        advance(&mut app, 0.0);
        let old = app.world().resource::<Canvas>().cached.as_ref().unwrap();
        let scene = old.scene;
        let revision = old.ink;
        let grid = old.view;
        let count = |app: &App| {
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&app.world().resource::<Canvas>().mesh)
                .unwrap()
                .count_vertices()
        };
        let drawn = count(&app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Backspace);
        advance(&mut app, 0.0);
        for _ in 0..4 {
            advance(&mut app, 0.25);
        }
        let clean = app.world().resource::<Canvas>().cached.as_ref().unwrap();
        assert_eq!(clean.scene, scene);
        assert_eq!(clean.view, grid);
        assert!(clean.ink > revision);
        assert!(clean.tip.is_none() && clean.target.is_none());
        assert!(count(&app) < drawn);
        assert!(count(&app) > 16, "grid, rulers and live marker remain");
    }

    #[test]
    fn canvas_map_omits_target_edge_arrow_hub_and_walls_but_retains_player_and_ink() {
        use bevy::mesh::VertexAttributeValues;
        let motion = Motion::new(Terrain::empty());
        for side in [260.0, 300.0, 420.0] {
            let grid = MapGrid::following(&motion, None, side);
            let marker = relative(motion.cell, grid.view.min);
            let colors = |mesh: Mesh| {
                let Some(VertexAttributeValues::Float32x4(colors)) =
                    mesh.attribute(Mesh::ATTRIBUTE_COLOR)
                else {
                    panic!("color inventory")
                };
                colors.clone()
            };
            let blank = colors(map_mesh(
                grid,
                side,
                None,
                false,
                motion.terrain(),
                &[],
                marker,
            ));
            // Four vertices per row/column boundary, plus the panel, marker and axes.
            assert!(blank.len() <= 4 * (grid.view.width + grid.view.height + 6) + 40);
            assert!(!blank.contains(&SAGE.to_linear().to_f32_array()));
            assert!(!blank.contains(&WALL.to_linear().to_f32_array()));
            // Only Vimmy's 16-sided body uses this ink: no doorway rectangles.
            assert_eq!(
                blank
                    .iter()
                    .filter(|c| **c == INK.to_linear().to_f32_array())
                    .count(),
                16
            );
            for target in [[2, 2], [100, 100]] {
                let mission = colors(map_mesh(
                    grid,
                    side,
                    target,
                    true,
                    motion.terrain(),
                    &[],
                    marker,
                ));
                assert!(mission.contains(&SAGE.to_linear().to_f32_array()));
                assert!(
                    mission
                        .iter()
                        .filter(|c| **c == INK.to_linear().to_f32_array())
                        .count()
                        > 16
                );
            }
            let trace = [(Vec2::ONE, Vec2::new(3.0, 2.0))];
            let drawn = colors(map_mesh(
                grid,
                side,
                None,
                false,
                motion.terrain(),
                &trace,
                marker,
            ));
            assert!(drawn.contains(&art::BODY_INK.to_linear().to_f32_array()));
            assert!(!drawn.contains(&SAGE.to_linear().to_f32_array()));
            assert!(drawn.len() > blank.len());
        }
    }

    #[test]
    fn level_mission_marker_does_not_imply_a_starting_cell_doorway() {
        use bevy::mesh::VertexAttributeValues;
        let grid = MapGrid::new(View::new([0, 0], None), 300.0);
        for hub in [false, true] {
            let mesh = map_mesh(
                grid,
                300.0,
                [2, 2],
                hub,
                &Terrain::empty(),
                &[],
                Vec2::splat(9.0),
            );
            let Some(VertexAttributeValues::Float32x4(colors)) =
                mesh.attribute(Mesh::ATTRIBUTE_COLOR)
            else {
                panic!("colors")
            };
            assert!(colors.contains(&SAGE.to_linear().to_f32_array()));
            let ink = colors
                .iter()
                .filter(|c| **c == INK.to_linear().to_f32_array())
                .count();
            if hub {
                assert!(ink > 16);
            } else {
                assert_eq!(
                    ink, 16,
                    "Levels retain the mascot and target, not a doorway"
                );
            }
        }
    }

    /// Opt-in CPU evidence only: no ECS, extraction, upload, GPU or window proof.
    /// Manually oversized rectangular Views bypass normal minimap cropping.
    #[test]
    #[ignore = "CPU geometry evidence gate; run explicitly with --release --nocapture"]
    fn fullmap_cpu_geometry_probe() {
        use crate::ink::Paths;
        use std::{hint::black_box, time::Instant};

        fn measure<T>(label: &str, mut operation: impl FnMut() -> T) {
            let cold = Instant::now();
            black_box(operation());
            let first = cold.elapsed().as_secs_f64() * 1000.0;
            for _ in 0..5 {
                black_box(operation());
            }
            let mut times = Vec::with_capacity(200);
            for _ in 0..200 {
                let start = Instant::now();
                black_box(operation());
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "CPU {label} first_ms={first:.3} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
                times[99], times[189], times[197], times[199]
            );
        }
        fn ink(width: usize, height: usize, dense: bool) -> Paths {
            let mut paths = Paths::default();
            if !dense {
                for y in 0..height as i64 {
                    paths.record([0, y], [width as i64 - 1, 0]);
                    if y + 1 < height as i64 {
                        let x = if y % 2 == 0 { width as i64 - 1 } else { 0 };
                        paths.record([x, y], [0, 1]);
                    }
                }
                return paths;
            }
            for x in 0..width as i64 {
                for y in 0..height as i64 {
                    for phase in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                        for direction in [[1, 0], [0, 1], [1, 1], [1, -1]] {
                            let end = offset([x, y], direction);
                            if end[0] >= width as i64 || end[1] < 0 || end[1] >= height as i64 {
                                continue;
                            }
                            // Saturate all four phase grids, retaining dense partial
                            // tips on a quarter of their otherwise complete edges.
                            let progress = if (x + y).rem_euclid(4) == 0 {
                                0.375
                            } else {
                                1.0
                            };
                            paths.record_exact(
                                Position {
                                    cell: [x, y],
                                    half: phase,
                                },
                                direction.map(|v| v * 2),
                                progress,
                            );
                        }
                    }
                }
            }
            paths
        }
        let levels =
            Levels::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
                .unwrap();
        let largest = levels
            .0
            .iter()
            .max_by_key(|l| {
                (l.bounds[1][0] - l.bounds[0][0] + 1) * (l.bounds[1][1] - l.bounds[0][1] + 1)
            })
            .unwrap();
        let mut fixtures = Vec::new();
        let width = (largest.bounds[1][0] - largest.bounds[0][0] + 1) as usize;
        let height = (largest.bounds[1][1] - largest.bounds[0][1] + 1) as usize;
        fixtures.push((
            "shipped",
            width,
            height,
            largest.terrain.clone(),
            largest.bounds[0],
        ));
        for (name, width, height, style) in [
            ("4x-corridor", 42, 30, 1),
            ("8x-wall", 60, 42, 2),
            ("16x-open", 84, 60, 0),
            ("rotated-wall", 60, 84, 2),
            ("narrow-corridor", 84, 3, 1),
            ("16x-wall", 84, 60, 2),
        ] {
            let floor = (0..width as i64).flat_map(|x| {
                (0..height as i64).filter_map(move |y| {
                    let open = match style {
                        0 => true,
                        1 => y % 2 == 0 || x == if y % 4 == 1 { width as i64 - 1 } else { 0 },
                        _ => x % 4 == 0 || y % 4 == 0,
                    };
                    open.then_some([x, y])
                })
            });
            fixtures.push((name, width, height, Terrain::fixed(floor), [0, 0]));
        }
        for &(width, height) in &[(84, 60), (60, 84)] {
            let mut rows = vec![".".repeat(width); height];
            rows[0].replace_range(0..1, "S");
            rows[height - 1].replace_range(width - 1..width, "T");
            let json = serde_json::json!({"id":"probe", "name":"Probe", "order":1, "max_moves":1024, "map":rows}).to_string();
            measure(&format!("loader/{width}x{height}"), || {
                crate::level::Level::parse(black_box(&json)).unwrap()
            });
            let level = crate::level::Level::parse(&json).unwrap();
            measure(&format!("route/{width}x{height}"), || {
                level
                    .terrain
                    .route_in_bounds(black_box([0, 0]), level.target, level.bounds)
                    .unwrap()
            });
        }
        for (name, width, height, terrain, min) in fixtures {
            for ink_kind in ["none", "long", "saturated"] {
                let paths = match ink_kind {
                    "none" => Paths::default(),
                    "long" => ink(width, height, false),
                    _ => ink(width, height, true),
                };
                // Generated paths are local. Query with local origin and transform
                // points into a rebased grid for the shipped terrain fixture too.
                for (projection, pitch, scroll, columns, rows) in [
                    (
                        "fit",
                        720.0 / width.max(height) as f32,
                        Vec2::ZERO,
                        width,
                        height,
                    ),
                    ("detail16", 16.0, Vec2::ZERO, width.min(45), height.min(32)),
                    ("detail80", 80.0, Vec2::ZERO, width.min(9), height.min(6)),
                    (
                        "follow-shift",
                        720.0 / width.max(height) as f32,
                        Vec2::new(0.375, 0.625),
                        width,
                        height,
                    ),
                ] {
                    let view = View {
                        min,
                        width: columns,
                        height: rows,
                    };
                    let grid = MapGrid {
                        view,
                        pitch,
                        origin: Vec2::new(GRID_LEFT_INSET, -24.0),
                        scroll,
                    };
                    let side = pitch * columns.max(rows) as f32 + GRID_PADDING;
                    let bounds = [-1, columns as i32, -1, rows as i32];
                    let label = format!("{name}/{width}x{height}/{ink_kind}/{projection}");
                    let first_sample_start = Instant::now();
                    let trace = paths.segments([0, 0], bounds);
                    let first_sample_ms = first_sample_start.elapsed().as_secs_f64() * 1000.0;
                    let build = || {
                        map_mesh(
                            black_box(grid),
                            side,
                            offset(min, [width as i64 - 1, height as i64 - 1]),
                            false,
                            black_box(&terrain),
                            black_box(&trace),
                            Vec2::splat(1.0),
                        )
                    };
                    // First-use geometry for this fixture/projection, before
                    // warm-up. This is not a process restart or cache flush.
                    let first_mesh_start = Instant::now();
                    let mesh = build();
                    let first_mesh_ms = first_mesh_start.elapsed().as_secs_f64() * 1000.0;
                    let vertices = mesh.count_vertices();
                    let indices = mesh.indices().unwrap().len();
                    let bytes = vertices * (12 + 16 + 12 + 8) + indices * 4;
                    use bevy::mesh::VertexAttributeValues;
                    let Some(VertexAttributeValues::Float32x3(positions)) =
                        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                    else {
                        panic!("missing positions")
                    };
                    assert!(positions.iter().flatten().all(|v| v.is_finite()));
                    assert!(mesh.indices().unwrap().iter().all(|i| i < vertices));
                    println!(
                        "GEOMETRY {label} sampled={} vertices={vertices} indices={indices} buffer_bytes={bytes} first_sample_ms={first_sample_ms:.3} first_mesh_ms={first_mesh_ms:.3}",
                        trace.len()
                    );
                    drop(mesh);
                    measure(&format!("{label}/sample"), || {
                        paths.segments(black_box([0, 0]), bounds)
                    });
                    measure(&format!("{label}/trace"), || {
                        let mut g = Geometry {
                            clip: Some(grid.rectangle()),
                            ..default()
                        };
                        draw_trace(&mut g, black_box(grid), black_box(&trace));
                        g.mesh()
                    });
                    measure(&format!("{label}/mesh"), build);
                    let combined = || {
                        let trace = paths.segments(black_box([0, 0]), bounds);
                        map_mesh(
                            black_box(grid),
                            side,
                            offset(min, [width as i64 - 1, height as i64 - 1]),
                            false,
                            black_box(&terrain),
                            black_box(&trace),
                            Vec2::splat(1.0),
                        )
                    };
                    measure(&format!("{label}/combined"), combined);
                    if width * height == 5040 && ink_kind == "saturated" && projection == "fit" {
                        // Second independent warm run of the maximal atomic-ink rebuild.
                        measure(&format!("{label}/combined-run2"), combined);
                    }
                }
            }
        }
    }

    fn compact_probe_trace(
        grid: MapGrid,
        segments: &[(Vec2, Vec2)],
    ) -> (Geometry, CompactStrokeStats) {
        compact_trace(grid, segments, grid.rectangle())
    }

    fn compact_probe_paths(width: usize, height: usize, kind: &str) -> crate::ink::Paths {
        let mut paths = crate::ink::Paths::default();
        if kind == "empty" {
            return paths;
        }
        if kind == "long" {
            for y in 0..height as i64 {
                paths.record([0, y], [width as i64 - 1, 0]);
                if y + 1 < height as i64 {
                    paths.record([if y % 2 == 0 { width as i64 - 1 } else { 0 }, y], [0, 1]);
                }
            }
            return paths;
        }
        for x in 0..width as i64 {
            for y in 0..height as i64 {
                for phase in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                    for direction in [[1, 0], [0, 1], [1, 1], [1, -1]] {
                        let end = offset([x, y], direction);
                        if end[0] >= width as i64 || end[1] < 0 || end[1] >= height as i64 {
                            continue;
                        }
                        let start = Position {
                            cell: [x, y],
                            half: phase,
                        };
                        let travel = if kind == "both-tips" {
                            0.25
                        } else if (x + y) % 4 == 0 {
                            0.375
                        } else {
                            1.0
                        };
                        paths.record_exact(start, direction.map(|v| v * 2), travel);
                        if kind == "both-tips" {
                            paths.record_exact(
                                start.advance(direction.map(|v| v * 2)),
                                direction.map(|v| v * -2),
                                0.25,
                            );
                        }
                    }
                }
            }
        }
        paths
    }

    fn compact_probe_validate(g: &Geometry, grid: MapGrid, stats: &CompactStrokeStats) {
        assert_eq!(stats.input, stats.clipped + stats.strips + stats.circles);
        assert_eq!(g.positions.len(), g.colors.len());
        assert!(g.positions.len() >= stats.strips * 8 + stats.circles * 32);
        let rect = grid.rectangle();
        for p in &g.positions {
            assert!(p.iter().all(|v| v.is_finite()));
            assert!(p[0] >= rect.min.x - 0.0001 && p[0] <= rect.max.x + 0.0001);
            assert!(p[1] >= rect.min.y - 0.0001 && p[1] <= rect.max.y + 0.0001);
        }
        assert!(g.indices.iter().all(|i| (*i as usize) < g.positions.len()));
        let halo = PAPER.to_linear().to_f32_array();
        let ink = art::BODY_INK.to_linear().to_f32_array();
        let first_ink = g
            .colors
            .iter()
            .position(|c| *c == ink)
            .unwrap_or(g.colors.len());
        assert!(g.colors[..first_ink].iter().all(|c| *c == halo));
        assert!(g.colors[first_ink..].iter().all(|c| *c == ink));
    }

    #[test]
    fn compact_probe_preserves_phases_disjoint_tips_caps_spawn_and_clipping() {
        let paths = compact_probe_paths(4, 4, "both-tips");
        let trace = paths.segments([0, 0], [-1, 4, -1, 4]);
        // 4x4 lattice: 24 cardinal +18 diagonal edges, two tips, four phases.
        assert_eq!(trace.len(), 42 * 2 * 4 + 1);
        for phase in [
            Vec2::ZERO,
            Vec2::new(0.5, 0.0),
            Vec2::new(0.0, 0.5),
            Vec2::splat(0.5),
        ] {
            let a = Vec2::splat(1.0) + phase;
            assert!(trace.contains(&(a, a + Vec2::X * 0.25)));
            assert!(trace.contains(&(a + Vec2::X * 0.75, a + Vec2::X)));
        }
        let mut grid = MapGrid {
            view: View {
                min: [0, 0],
                width: 4,
                height: 4,
            },
            pitch: 80.0,
            origin: Vec2::new(0.0, 320.0),
            scroll: Vec2::ZERO,
        };
        let (g, stats) = compact_probe_trace(grid, &trace);
        compact_probe_validate(&g, grid, &stats);
        assert_eq!(stats.circles, 1);
        assert_eq!(stats.strips + stats.clipped, trace.len() - 1);
        assert!(g.positions.len() >= stats.strips * 8 + 32);
        assert!(g.positions.len() <= stats.strips * 16 + 40);
        // Separate tips remain separated at readable detail; cap extends by
        // exactly half the ink width, with reversal producing the same quad.
        let a = Vec2::splat(1.0);
        let b = a + Vec2::X * 0.25;
        let (forward, _) = compact_probe_trace(grid, &[(a, b)]);
        let (reverse, _) = compact_probe_trace(grid, &[(b, a)]);
        for point in &forward.positions {
            assert!(reverse.positions.contains(point));
        }
        let end = grid.cell(grid.view.min) + b * grid.pitch;
        let last = &forward.positions[4..8];
        assert!(
            last.iter()
                .any(|p| (p[0] - (end.x + grid.trace_width() * 0.5)).abs() < 0.0001)
        );
        let spawn = compact_probe_trace(grid, &[(Vec2::ZERO, Vec2::ZERO)]).0;
        assert_eq!(spawn.positions.len(), 32);
        assert_eq!(spawn.indices.len(), 84);
        let center = grid.cell([0, 0]);
        for p in &spawn.positions[16..] {
            assert!(
                (Vec2::new(p[0], p[1]).distance(center) - grid.trace_width() * 0.5).abs() < 0.0001
            );
        }
        let second = compact_probe_trace(grid, &[(a + Vec2::X * 0.75, a + Vec2::X)]).0;
        let left_end = forward.positions[4..]
            .iter()
            .map(|p| p[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let right_start = second.positions[4..]
            .iter()
            .map(|p| p[0])
            .fold(f32::INFINITY, f32::min);
        assert!(
            right_start - left_end > 30.0,
            "disjoint tips retain their gap at 80 px"
        );
        let join = a + Vec2::X;
        let corner = compact_probe_trace(grid, &[(a, join), (join, join + Vec2::Y)]).0;
        let point = grid.cell(grid.view.min) + join * grid.pitch;
        for quad in corner.positions[8..].as_chunks::<4>().0 {
            assert!(quad.iter().any(|p| p[0] < point.x));
            assert!(quad.iter().any(|p| p[0] > point.x));
            assert!(quad.iter().any(|p| p[1] < point.y));
            assert!(quad.iter().any(|p| p[1] > point.y));
        }
        grid.scroll = Vec2::new(0.375, 0.625);
        let clipped = [
            (Vec2::splat(-20.0), Vec2::splat(20.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0)),
            (Vec2::new(2.0, 1.0), Vec2::new(2.0, 2.0)),
        ];
        let (g, stats) = compact_probe_trace(grid, &clipped);
        compact_probe_validate(&g, grid, &stats);
        assert_eq!(stats.strips, 3);
        for pitch in [0.001, 0.0, -1.0, f32::NAN] {
            grid.pitch = pitch;
            let (g, stats) = compact_probe_trace(grid, &trace);
            assert!(stats.invalid_viewport && g.positions.is_empty());
        }
    }

    #[test]
    #[ignore = "focused compact-strip experiment; invoke explicitly in release and optimized test profiles"]
    fn compact_fullmap_cpu_probe() {
        use std::{hint::black_box, time::Instant};
        fn measure<T>(label: &str, mut op: impl FnMut() -> T) -> f64 {
            let first = Instant::now();
            black_box(op());
            let first = first.elapsed().as_secs_f64() * 1000.0;
            for _ in 0..5 {
                black_box(op());
            }
            let mut times = Vec::with_capacity(200);
            for _ in 0..200 {
                let start = Instant::now();
                black_box(op());
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            times.sort_by(f64::total_cmp);
            println!(
                "COMPACT {label} first_ms={first:.3} p50={:.3} p95={:.3} p99={:.3} max={:.3}",
                times[99], times[189], times[197], times[199]
            );
            times[189]
        }
        let cases = [
            (
                "84x60-saturated-fit",
                84,
                60,
                "saturated",
                84,
                60,
                720.0 / 84.0,
                Vec2::ZERO,
            ),
            (
                "84x60-saturated-follow",
                84,
                60,
                "saturated",
                84,
                60,
                720.0 / 84.0,
                Vec2::new(0.375, 0.625),
            ),
            (
                "60x84-saturated-fit",
                60,
                84,
                "saturated",
                60,
                84,
                720.0 / 84.0,
                Vec2::ZERO,
            ),
            (
                "60x84-saturated-follow",
                60,
                84,
                "saturated",
                60,
                84,
                720.0 / 84.0,
                Vec2::new(0.375, 0.625),
            ),
            (
                "84x60-saturated-detail16",
                84,
                60,
                "saturated",
                45,
                32,
                16.0,
                Vec2::ZERO,
            ),
            (
                "84x60-saturated-detail80",
                84,
                60,
                "saturated",
                9,
                6,
                80.0,
                Vec2::ZERO,
            ),
            (
                "84x60-long-fit",
                84,
                60,
                "long",
                84,
                60,
                720.0 / 84.0,
                Vec2::ZERO,
            ),
            (
                "84x60-empty-fit",
                84,
                60,
                "empty",
                84,
                60,
                720.0 / 84.0,
                Vec2::ZERO,
            ),
            (
                "84x60-both-tips-fit",
                84,
                60,
                "both-tips",
                84,
                60,
                720.0 / 84.0,
                Vec2::ZERO,
            ),
            (
                "84x60-both-tips-follow",
                84,
                60,
                "both-tips",
                84,
                60,
                720.0 / 84.0,
                Vec2::new(0.375, 0.625),
            ),
            (
                "440x320-both-tips-fit",
                84,
                60,
                "both-tips",
                84,
                60,
                3.0,
                Vec2::new(0.375, 0.625),
            ),
        ];
        let mut fixtures = Vec::new();
        for (name, width, height, kind, columns, rows, pitch, scroll) in cases {
            let paths = compact_probe_paths(width, height, kind);
            let terrain = Terrain::fixed(
                (0..width as i64).flat_map(|x| (0..height as i64).map(move |y| [x, y])),
            );
            let grid = MapGrid {
                view: View {
                    min: [0, 0],
                    width: columns,
                    height: rows,
                },
                pitch,
                origin: Vec2::new(GRID_LEFT_INSET, -24.0),
                scroll,
            };
            fixtures.push((name, width, height, kind, paths, terrain, grid));
        }
        let mut worst = (0.0, 0);
        for (index, (name, width, height, kind, paths, terrain, grid)) in
            fixtures.iter().enumerate()
        {
            let grid = *grid;
            let bounds = [-1, grid.view.width as i32, -1, grid.view.height as i32];
            let side = grid.pitch * grid.view.width.max(grid.view.height) as f32 + GRID_PADDING;
            let sample_start = Instant::now();
            let trace = paths.segments([0, 0], bounds);
            let sample_ms = sample_start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            let (g, stats) = compact_probe_trace(grid, &trace);
            let mesh = g.mesh();
            let first_mesh_ms = start.elapsed().as_secs_f64() * 1000.0;
            let (g, checked) = compact_probe_trace(grid, &trace);
            compact_probe_validate(&g, grid, &checked);
            assert!(!stats.invalid_viewport);
            assert_eq!(
                stats.circles,
                usize::from(*name != "440x320-both-tips-fit" && !name.ends_with("follow"))
            );
            let vertices = mesh.count_vertices();
            let indices = mesh.indices().unwrap().len();
            let terrain_mesh = map_mesh(
                grid,
                side,
                [*width as i64 - 1, *height as i64 - 1],
                false,
                terrain,
                &[],
                Vec2::splat(1.0),
            );
            let total_vertices = vertices + terrain_mesh.count_vertices();
            let total_indices = indices + terrain_mesh.indices().unwrap().len();
            println!(
                "COMPACT_GEOMETRY {name} sampled={} strips={} circles={} clipped={} ink_vertices={vertices} ink_indices={indices} ink_bytes={} total_vertices={total_vertices} total_indices={total_indices} total_bytes={} first_sample_ms={sample_ms:.3} first_mesh_ms={first_mesh_ms:.3}",
                trace.len(),
                stats.strips,
                stats.circles,
                stats.clipped,
                vertices * 48 + indices * 4,
                total_vertices * 48 + total_indices * 4
            );
            drop((mesh, terrain_mesh, g));
            measure(&format!("{name}/sample"), || {
                paths.segments(black_box([0, 0]), bounds)
            });
            measure(&format!("{name}/tessellate-mesh"), || {
                compact_probe_trace(black_box(grid), black_box(&trace))
                    .0
                    .mesh()
            });
            let combined = || {
                let trace = paths.segments(black_box([0, 0]), bounds);
                (
                    map_mesh(
                        black_box(grid),
                        side,
                        [*width as i64 - 1, *height as i64 - 1],
                        false,
                        black_box(terrain),
                        &[],
                        Vec2::splat(1.0),
                    ),
                    compact_probe_trace(black_box(grid), black_box(&trace))
                        .0
                        .mesh(),
                )
            };
            let p95 = measure(&format!("{name}/combined"), combined);
            if p95 > worst.0 {
                worst = (p95, index);
            }
            // Existing rounded measurements suffice except for the newly added
            // two-ended-tip/small-viewport fixtures, which need their own baseline.
            if *kind == "both-tips" {
                measure(&format!("{name}/rounded-combined"), || {
                    let trace = paths.segments(black_box([0, 0]), bounds);
                    map_mesh(
                        black_box(grid),
                        side,
                        [*width as i64 - 1, *height as i64 - 1],
                        false,
                        black_box(terrain),
                        black_box(&trace),
                        Vec2::splat(1.0),
                    )
                });
            }
        }
        let (name, width, height, _, paths, terrain, grid) = &fixtures[worst.1];
        let grid = *grid;
        let bounds = [-1, grid.view.width as i32, -1, grid.view.height as i32];
        let side = grid.pitch * grid.view.width.max(grid.view.height) as f32 + GRID_PADDING;
        println!("COMPACT_WORST {name} repeat_after_all_cases=true");
        measure(&format!("{name}/combined-worst-run2"), || {
            let trace = paths.segments(black_box([0, 0]), bounds);
            (
                map_mesh(
                    black_box(grid),
                    side,
                    [*width as i64 - 1, *height as i64 - 1],
                    false,
                    black_box(terrain),
                    &[],
                    Vec2::splat(1.0),
                ),
                compact_probe_trace(black_box(grid), black_box(&trace))
                    .0
                    .mesh(),
            )
        });
    }

    fn trace_positions(mesh: &Mesh) -> Vec<Vec2> {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("map positions");
        };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("map colors");
        };
        let ink = art::BODY_INK.to_linear().to_f32_array();
        positions
            .iter()
            .zip(colors)
            .filter_map(|(p, color)| (*color == ink).then_some(Vec2::new(p[0], p[1])))
            .collect()
    }

    fn cached_grid(canvas: &Canvas) -> MapGrid {
        let key = canvas.cached.as_ref().unwrap();
        MapGrid {
            scroll: key.scroll,
            ..MapGrid::new(key.view, key.side)
        }
    }

    fn marker_center(mesh: &Mesh) -> Vec2 {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("map positions");
        };
        // The final glyph is a 16-vertex body followed by two 4-vertex eyes.
        positions[positions.len() - 24..positions.len() - 8]
            .iter()
            .map(|p| Vec2::new(p[0], p[1]))
            .sum::<Vec2>()
            / 16.0
    }

    #[test]
    fn trace_strokes_and_halos_are_clipped_to_the_grid_at_every_size() {
        let view = View::new([0, 0], None);
        for side in [260.0, 300.0, 340.0, 380.0, 420.0] {
            let grid = MapGrid::new(view, side);
            let rect = grid.rectangle();
            assert!(grid.trace_width() < grid.pitch * 0.26);
            assert!(grid.trace_width() + TRACE_BORDER < grid.pitch * 0.5);
            for (a, b) in [
                (Vec2::new(2.0, 3.0), Vec2::new(14.0, 3.0)),
                (Vec2::new(4.0, 4.0), Vec2::new(13.0, 13.0)),
                (Vec2::new(-999.0, 10.0), Vec2::new(999.0, 10.0)),
                (Vec2::new(-999.0, -999.0), Vec2::new(999.0, 999.0)),
            ] {
                let mut g = Geometry::default();
                draw_trace(&mut g, grid, &[(a, b)]);
                for p in &g.positions {
                    let point = Vec2::new(p[0], p[1]);
                    assert!(
                        point.cmpge(rect.min - Vec2::splat(0.01)).all()
                            && point.cmple(rect.max + Vec2::splat(0.01)).all(),
                        "halo outside grid: {point:?}"
                    );
                }
                let points = trace_positions(&g.mesh());
                assert!(!points.is_empty());
                let center = grid.cell(view.min) + a * grid.pitch;
                let normal = (b - a).normalize().perp();
                for point in points {
                    assert!(point.is_finite());
                    assert!(
                        point.cmpge(rect.min - Vec2::splat(0.01)).all()
                            && point.cmple(rect.max + Vec2::splat(0.01)).all(),
                        "trace outside grid: {point:?}, {rect:?}"
                    );
                    assert!((point - center).dot(normal).abs() <= grid.trace_width() * 0.5 + 0.02);
                }
            }
            let mut g = Geometry::default();
            draw_trace(&mut g, grid, &[(Vec2::splat(-100.0), Vec2::splat(-99.0))]);
            assert!(
                g.positions.is_empty(),
                "off-map history must not reach rulers or footer"
            );
        }
        assert_eq!(
            clip_segment(
                Vec2::ZERO,
                Vec2::ZERO,
                Rect::from_corners(Vec2::NEG_ONE, Vec2::ONE)
            ),
            Some((Vec2::ZERO, Vec2::ZERO))
        );
    }

    #[test]
    fn trace_is_bolder_and_darker_than_axes_and_all_halos_precede_ink() {
        let luminance = |color: Color| {
            let c = color.to_linear();
            c.red * 0.2126 + c.green * 0.7152 + c.blue * 0.0722
        };
        assert!((luminance(AXIS) + 0.05) / (luminance(art::BODY_INK) + 0.05) > 3.0);
        assert!(luminance(AXIS) < luminance(GRID));
        for side in [260.0, 300.0, 340.0, 380.0, 420.0] {
            let grid = MapGrid::new(View::new([0, 0], None), side);
            assert!(
                grid.trace_width() >= 2.0,
                "coordinate axes are only one pixel wide"
            );
            let mut g = Geometry::default();
            draw_trace(
                &mut g,
                grid,
                &[
                    (Vec2::new(4.0, 5.0), Vec2::new(12.0, 5.0)),
                    (Vec2::new(8.0, 2.0), Vec2::new(8.0, 10.0)),
                ],
            );
            let last_halo = g
                .colors
                .iter()
                .rposition(|c| *c == PAPER.to_linear().to_f32_array())
                .unwrap();
            let first_ink = g
                .colors
                .iter()
                .position(|c| *c == art::BODY_INK.to_linear().to_f32_array())
                .unwrap();
            assert!(
                last_halo < first_ink,
                "a later halo must never cut through another ink leg"
            );
        }
    }

    #[test]
    fn trace_uses_the_shared_history_with_partial_tips_and_bounded_sampling() {
        let mut paths = crate::ink::Paths::default();
        paths.record([0, 0], [100_000, 0]);
        paths.record_progress([50_000, 0], [1, 1], 0.35);
        let view = View::new([50_000, 0], None);
        let segments = paths.segments(view.min, [-1, view.width as i32, -1, view.height as i32]);
        assert!(segments.len() < 30);
        let grid = MapGrid::new(view, 300.0);
        let mut g = Geometry::default();
        draw_trace(&mut g, grid, &segments);
        let points = trace_positions(&g.mesh());
        let partial_tip = grid.cell([50_000, 0]) + Vec2::splat(0.35) * grid.pitch;
        assert!(
            points
                .iter()
                .any(|point| point.distance(partial_tip) < grid.trace_width())
        );
        assert!(points.len() < 1000);
        let before = paths.revision();
        paths.record([100_000, 0], [-100_000, 0]);
        assert_eq!(
            paths.revision(),
            before,
            "retracing must not add map history"
        );
    }

    #[test]
    fn local_coverage_is_always_nineteen_with_nine_cells_each_way() {
        for player in [[0, 0], [-200, 400], [i64::MIN, i64::MAX]] {
            let view = View::new(player, None);
            assert_eq!((view.width, view.height), (19, 19));
            assert_eq!(view.relative(player), [9, 9]);
            assert!(view.contains(offset(player, [-9, 9])));
            assert!(!view.contains(offset(player, [10, 0])));
        }
    }

    #[test]
    fn small_levels_fit_but_large_levels_never_shrink_their_cells_to_fit() {
        let small = View::new([0, 0], Some([[-1, -7], [7, 1]]));
        assert_eq!(
            small,
            View {
                min: [-1, -7],
                width: 9,
                height: 9
            }
        );
        for player in [[0, 0], [30, -30], [62, -62]] {
            let view = View::new(player, Some([[-1, -63], [62, 0]]));
            assert_eq!((view.width, view.height), (19, 19));
            assert!(view.contains(player));
            assert!(view.min[0] >= -1 && view.min[0] + 18 <= 62);
            assert!(view.min[1] >= -63 && view.min[1] + 18 <= 0);
        }
    }

    #[test]
    fn every_shipped_level_and_its_entire_one_batch_route_fit_at_every_panel_size() {
        let levels =
            Levels::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
                .unwrap();
        let last = levels.0.last().unwrap();
        assert_eq!(last.id, "labyrinth-03");
        let last_view = View::new(HUB_ENTRY, Some(last.bounds));
        assert_eq!((last_view.width, last_view.height), (21, 15));
        for level in &levels.0 {
            let view = View::new(HUB_ENTRY, Some(level.bounds));
            assert_eq!(
                view.min, level.bounds[0],
                "{} must not be cropped",
                level.id
            );
            assert!(view.contains(level.bounds[1]));
            assert!(view.contains(HUB_ENTRY) && view.contains(level.target));
            let route = level.terrain.route(HUB_ENTRY, level.target, 64).unwrap();
            assert!(
                route.iter().all(|cell| view.contains(*cell)),
                "{} hides part of its solution",
                level.id
            );
            assert_eq!(View::new(level.target, Some(level.bounds)), view);
            for (from, to) in route.iter().zip(route.iter().skip(1)) {
                let mut motion = Motion::new(level.terrain.clone());
                motion.cell = *from;
                let direction = relative(*to, *from);
                let presses: Vec<_> = crate::motion::Direction::ALL
                    .into_iter()
                    .filter(|d| d.delta() == direction)
                    .collect();
                motion.tick(0.0, &presses, [false; 4], true, false, Vec2::splat(1000.0));
                motion.tick(
                    crate::motion::STEP_SECONDS * 0.5,
                    &[],
                    [false; 4],
                    true,
                    false,
                    Vec2::splat(1000.0),
                );
                assert!(motion.moving());
                assert_eq!(
                    View::following(&motion, Some(level.bounds)),
                    view,
                    "animated marker must not crop {}",
                    level.id
                );
                assert_eq!(
                    MapGrid::following(&motion, Some(level.bounds), 300.0).scroll,
                    Vec2::ZERO
                );
            }
            for setting in -1..=3 {
                let rectangle = panel(Vec2::new(960.0, 640.0), setting, Mode::Level(0)).unwrap();
                let side = grid_reference_side(rectangle);
                let grid = MapGrid::new(view, side);
                assert!(grid.pitch >= MIN_CELL_SIDE);
                let mesh = map_mesh(
                    grid,
                    side,
                    level.target,
                    false,
                    &level.terrain,
                    &[],
                    relative(HUB_ENTRY, view.min),
                );
                assert!(mesh.count_vertices() < 4000);
            }
        }
    }

    #[test]
    fn resize_is_bounded_cancels_opposites_and_never_changes_coverage() {
        let view = View::new([0, 0], None);
        for i in -1..=3 {
            let rectangle = panel(Vec2::new(960.0, 640.0), i, Mode::Canvas).unwrap();
            let side = grid_reference_side(rectangle);
            // The nested-cycle footer leaves 380px for the largest panel
            // at this window size; resizing still preserves every sampled cell.
            assert_eq!(side, (300.0 + f32::from(i) * 40.0).min(380.0));
            assert_eq!(MapGrid::new(view, side).view, view);
            assert_eq!(resize(i, true, true), i);
        }
        assert_eq!(resize(-1, false, true), -1);
        assert_eq!(resize(3, true, false), 3);
    }

    #[test]
    fn panel_trims_unused_space_without_changing_grid_pitch_or_ruler_gap() {
        let view = View::new([0, 0], None);
        for setting in -1..=3 {
            let size = Vec2::new(1440.0, 960.0);
            let side = 300.0 + f32::from(setting) * 40.0;
            for (mode, footer_height) in [(Mode::Canvas, 18.0), (Mode::Level(0), 30.0)] {
                let panel = panel(size, setting, mode).unwrap();
                let grid = MapGrid::new(view, grid_reference_side(panel));
                assert_eq!(grid.pitch, MapGrid::new(view, side).pitch);
                let content = grid.rectangle();
                // Moving the left panel edge in must not move the grid or its rulers.
                let old_grid_x = panel.max.x - (side - PANEL_RIGHT_TRIM) + 34.0;
                assert!((panel.min.x + content.min.x - old_grid_x).abs() < 0.001);
                assert!((content.min.x - 22.0).abs() < 0.001);
                assert!((panel.width() - content.max.x - 12.0).abs() < 0.001);
                assert!((content.min.y + panel.height() - footer_height).abs() < 0.001);
                let font = grid.ruler_font();
                let top = ruler_top_inset(font);
                let side = ruler_side_inset(top, font);
                assert!((top - RULER_DIGIT_DEPTH * font - RULER_GRID_GAP).abs() < 0.001);
                assert!((side + RULER_DIGIT_RIGHT_BEARING * font - RULER_GRID_GAP).abs() < 0.001);
            }
        }
    }

    #[test]
    fn map_stays_clear_of_existing_hud_controls_and_character() {
        for width in (440..=2560).step_by(40) {
            for height in (320..=1440).step_by(40) {
                let size = Vec2::new(width as f32, height as f32);
                for setting in -1..=3 {
                    let Some(rectangle) = panel(size, setting, Mode::Canvas) else {
                        continue;
                    };
                    assert!(grid_reference_side(rectangle) >= MIN_PANEL_SIDE);
                    assert!(rectangle.min.y > -size.y * 0.5 + scene::footer_height(size));
                    let menu = scene::FooterLayout::new(size, Mode::Canvas, true);
                    assert!(rectangle.min.y > menu.menu_top());
                    assert!(rectangle.max.x < size.x * 0.5);
                    if rectangle.min.x + size.x * 0.5 < 500.0 * scene::ui_scale(size) {
                        assert!(rectangle.max.y < size.y * 0.5 - scene::header_height(size));
                    }
                    let (frame, bias) = movement_frame(size, Some(rectangle));
                    assert!(
                        bias.x + frame.x * 0.25 + 70.0 < rectangle.min.x,
                        "size={size:?} setting={setting} frame={frame:?} bias={bias:?} map={rectangle:?}"
                    );
                }
            }
        }
        assert!(panel(Vec2::new(440.0, 320.0), 0, Mode::Canvas).is_none());
    }

    #[test]
    fn signed_ruler_labels_keep_zero_and_do_not_collide_at_level_edges() {
        let view = View::new([62, -62], Some([[-1, -63], [62, 0]]));
        for side in [260.0, 300.0, 340.0, 380.0, 420.0] {
            let grid = MapGrid::new(view, side);
            let step = grid.ruler_step(MapPoint::new([62, -62], Vec2::ZERO));
            assert!(step >= 1);
            assert_eq!(0_i64.rem_euclid(step), 0);
            assert!(step as f32 * grid.pitch >= 3.0 * grid.ruler_font() * 0.6 + 1.0);
        }
        assert_eq!(
            MapGrid::new(View::new([0, 0], None), 300.0).ruler_step(MapPoint::default()),
            1
        );
    }

    #[test]
    fn hidden_startup_canvas_has_nonempty_gpu_buffers() {
        let mut app = App::new();
        app.init_resource::<crate::map_view::MapState>()
            .init_resource::<crate::DirectionChords>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            );
        app.update();
        let canvas = app.world().resource::<Canvas>();
        let mesh = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&canvas.mesh)
            .unwrap();
        assert_eq!(mesh.count_vertices(), 4);
        assert_eq!(mesh.indices().unwrap().len(), 6);
    }

    fn paint_app() -> App {
        let mut app = App::new();
        let levels =
            Levels::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels"))
                .unwrap();
        let mut game = Game::new(crate::world::DEFAULT_SEED);
        let mut motion = Motion::default();
        let mut mission = Mission::fixed([0, 0]);
        game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
        app.init_resource::<crate::map_view::MapState>()
            .init_resource::<crate::DirectionChords>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .init_resource::<Preferences>()
            .insert_resource(game)
            .insert_resource(levels)
            .insert_resource(motion)
            .insert_resource(mission)
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            )
            .add_systems(Update, (paint, crate::hud::apply_visibility).chain());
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
    fn square_minimap_shows_the_same_ruler_labels_on_both_axes_at_every_size() {
        let mut app = paint_app();
        app.world_mut().resource_mut::<Game>().mode = Mode::Canvas;
        crate::tests::window_mut(&mut app)
            .resolution
            .set(1440.0, 960.0);
        for setting in -1..=3 {
            app.world_mut().resource_mut::<Preferences>().minimap_size = setting;
            app.update();
            let grid = cached_grid(app.world().resource::<Canvas>());
            let step = grid.ruler_step(public_player(app.world().resource::<Motion>()));
            if setting == -1 {
                assert_eq!(step, 2);
            }
            let expected: Vec<_> = (-9_i64..=9)
                .filter(|value| value.rem_euclid(step) == 0)
                .map(i64::unsigned_abs)
                .collect();
            let mut ticks = [Vec::new(), Vec::new()];
            let mut query = app.world_mut().query::<(&Node, &Text2d, &Transform)>();
            for (node, label, transform) in query.iter(app.world()) {
                if transform.scale != Vec3::ZERO {
                    let axis = match node {
                        Node::X(_) => 0,
                        Node::Y(_) => 1,
                        _ => continue,
                    };
                    ticks[axis]
                        .push((transform.translation[axis], label.0.parse::<u64>().unwrap()));
                }
            }
            ticks[0].sort_by(|a, b| a.0.total_cmp(&b.0));
            ticks[1].sort_by(|a, b| b.0.total_cmp(&a.0));
            for axis in ticks {
                assert_eq!(
                    axis.into_iter().map(|(_, label)| label).collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }

    fn assert_public_minimap_frame(app: &mut App) {
        use bevy::mesh::VertexAttributeValues;
        let motion = app.world().resource::<Motion>();
        let camera = motion.pose(false).camera;
        let canvas = app.world().resource::<Canvas>();
        let grid = cached_grid(canvas);
        let mesh = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&canvas.mesh)
            .unwrap();
        let marker = marker_center(mesh);
        if !matches!(app.world().resource::<Game>().mode, Mode::Level(_)) {
            assert!(marker.distance(grid.rectangle().center()) < 0.001);
        }
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions")
        };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("colors")
        };
        let axes: Vec<_> = positions
            .iter()
            .zip(colors)
            .filter(|(_, c)| **c == AXIS.to_linear().to_f32_array())
            .map(|(p, _)| Vec2::new(p[0], p[1]))
            .collect();
        assert_eq!(axes.len(), 8);
        let vertical_x = axes[..4].iter().map(|p| p.x).sum::<f32>() * 0.25;
        assert!(
            (vertical_x - marker.x).abs() < 0.001,
            "vertical crosshair lagged behind the animated marker"
        );
        let horizontal_y = axes[4..].iter().map(|p| p.y).sum::<f32>() * 0.25;
        assert!(
            (horizontal_y - marker.y).abs() < 0.001,
            "horizontal crosshair lagged behind the animated marker: {horizontal_y} vs {}",
            marker.y
        );
        let panel = panel(
            Vec2::new(960.0, 640.0),
            app.world().resource::<Preferences>().minimap_size,
            app.world().resource::<Game>().mode,
        )
        .unwrap();
        let origin = camera + Vec2::new(panel.min.x, panel.max.y);
        let font_size = grid.ruler_font();
        let top_inset = ruler_top_inset(font_size);
        let mut nodes = app
            .world_mut()
            .query::<(&Node, &Text2d, &Transform, &Anchor)>();
        let mut zeros = [0; 2];
        for (node, text, t, anchor) in nodes.iter(app.world()) {
            if t.scale == Vec3::ZERO {
                continue;
            }
            let axis = match node {
                Node::X(_) => {
                    assert_eq!(*anchor, Anchor::CENTER);
                    assert!(
                        (t.translation.y - origin.y - (grid.origin.y + top_inset)).abs() < 0.01
                    );
                    0
                }
                Node::Y(_) => {
                    assert_eq!(*anchor, Anchor::CENTER_RIGHT);
                    let right = grid.origin.x - ruler_side_inset(top_inset, font_size);
                    assert!((t.translation.x - origin.x - right).abs() < 0.01);
                    1
                }
                _ => continue,
            };
            let actual = (t.translation.truncate() - origin)[axis];
            let value = ((actual - marker[axis]) / grid.pitch).round() as i64;
            assert_eq!(text.0, value.unsigned_abs().to_string());
            let expected = marker[axis] + value as f32 * grid.pitch;
            // Subtracting the boosted world camera from f32 text transforms
            // can lose a few thousandths of a logical pixel at distance 999.
            assert!(
                (actual - expected).abs() < 0.01,
                "ruler drift: axis={axis} offset={value} actual={actual} expected={expected}"
            );
            zeros[axis] += usize::from(value == 0);
        }
        assert_eq!(
            zeros,
            [1, 1],
            "each ruler zero must share the rendered crosshair"
        );
    }

    #[test]
    fn normal_crosshair_and_ruler_zero_track_the_public_animated_tip() {
        use crate::motion::{Direction, STEP_SECONDS};
        let mut app = paint_app();
        app.world_mut().resource_mut::<Game>().mode = Mode::Canvas;
        let mut motion = Motion::new(Terrain::empty());
        motion.tick(
            0.0,
            &[Direction::Up],
            [false; 4],
            true,
            false,
            Vec2::splat(1000.0),
        );
        motion.tick(
            STEP_SECONDS * 0.5,
            &[],
            [false; 4],
            true,
            false,
            Vec2::splat(1000.0),
        );
        app.insert_resource(motion);
        app.update();
        assert_eq!(
            app.world().resource::<Motion>().cell,
            [0, 0],
            "the test must be between logical landings"
        );
        assert_public_minimap_frame(&mut app);
    }

    #[test]
    fn normal_rulers_remain_tip_phased_through_modes_boosts_half_cells_and_rebases() {
        use crate::motion::{Direction, MotionMode};
        let mut app = paint_app();
        let frame = Vec2::splat(1000.0);
        for mode in [Mode::Journey, Mode::Canvas] {
            app.world_mut().resource_mut::<Game>().mode = mode;
            for origin in [[0, 0], [i64::MAX - 5000, i64::MIN + 5000]] {
                for setting in [-1, 3] {
                    app.world_mut().resource_mut::<Preferences>().minimap_size = setting;
                    for motion_mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
                        app.world_mut().resource_mut::<Preferences>().motion = motion_mode;
                        for half in [false, true] {
                            for presses in [
                                vec![Direction::Right],
                                vec![Direction::Left],
                                vec![Direction::Up],
                                vec![Direction::Down],
                                vec![Direction::Up, Direction::Right],
                                vec![Direction::Left, Direction::Down],
                            ] {
                                for speed in [1, 999] {
                                    for phase in [0.0, 0.49, 0.51, 1.0] {
                                        let mut motion = Motion::new(Terrain::empty());
                                        motion.cell = origin;
                                        motion.add_speed(speed - 1);
                                        if half {
                                            motion.subtract_half();
                                        }
                                        motion.tick_mode(
                                            0.0,
                                            &presses,
                                            [false; 4],
                                            true,
                                            motion_mode,
                                            frame,
                                        );
                                        let seconds = motion.step_seconds() * phase;
                                        crate::motion::advance_frames(
                                            &mut motion,
                                            seconds,
                                            motion_mode.reduced(),
                                            frame,
                                        );
                                        app.insert_resource(motion);
                                        app.update();
                                        assert_public_minimap_frame(&mut app);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn finite_layout_rulers_follow_the_marker_rather_than_the_viewport_center() {
        use crate::motion::{Direction, STEP_SECONDS};
        let mut app = paint_app();
        let index = app.world().resource::<Levels>().0.len() - 1;
        let bounds = app.world().resource::<Levels>().0[index].bounds;
        app.world_mut().resource_mut::<Game>().mode = Mode::Level(index);
        for setting in [-1, 3] {
            app.world_mut().resource_mut::<Preferences>().minimap_size = setting;
            for origin in [offset(bounds[0], [2, 2]), offset(bounds[1], [-2, -2])] {
                for half in [false, true] {
                    for phase in [0.0, 0.49, 0.51, 1.0] {
                        let mut motion = Motion::new(Terrain::empty());
                        motion.cell = origin;
                        if half {
                            motion.subtract_half();
                        }
                        motion.tick(
                            0.0,
                            &[Direction::Right],
                            [false; 4],
                            true,
                            false,
                            Vec2::splat(1000.0),
                        );
                        crate::motion::advance_frames(
                            &mut motion,
                            STEP_SECONDS * phase,
                            false,
                            Vec2::splat(1000.0),
                        );
                        app.insert_resource(motion);
                        app.update();
                        assert_public_minimap_frame(&mut app);
                    }
                }
            }
        }
    }

    #[test]
    fn half_cell_markers_rulers_crosshairs_and_target_offsets_share_the_exact_position() {
        use crate::motion::{Direction, STEP_SECONDS};
        let mut app = paint_app();
        app.world_mut().resource_mut::<Mission>().target = [4, 0];
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            *motion = Motion::default();
            motion.subtract_half();
            motion.tick(
                0.0,
                &[Direction::Left, Direction::Up],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
            motion.tick(
                STEP_SECONDS,
                &[],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
        }
        app.update();
        let expected = Position {
            cell: [-1, 0],
            half: [1, 1],
        };
        let canvas = app.world().resource::<Canvas>();
        assert_eq!(canvas.cached.as_ref().unwrap().player, expected);
        let grid = cached_grid(canvas);
        assert!(grid.ruler_step(MapPoint::new(expected.cell, expected.fraction())) >= 1);
        let mut texts = app.world_mut().query::<(&Node, &Text2d)>();
        let mut zero_rulers = 0;
        for (node, text) in texts.iter(app.world()) {
            match node {
                Node::Target => assert_eq!(text.0, "offset +4.5:-0.5 cells"),
                Node::X(_) | Node::Y(_) => {
                    assert!(
                        text.0.parse::<u64>().is_ok(),
                        "rulers use whole offsets phased to the half-cell player"
                    );
                    zero_rulers += usize::from(text.0 == "0");
                }
                _ => {}
            }
        }
        assert_eq!(zero_rulers, 2);
    }

    #[test]
    fn settled_minimap_does_not_dirty_transforms() {
        #[derive(Resource, Default)]
        struct Changes(usize);
        let mut app = paint_app();
        app.init_resource::<Changes>().add_systems(
            Update,
            (|nodes: Query<(), (With<Node>, Changed<Transform>)>, mut changed: ResMut<Changes>| {
                changed.0 = nodes.iter().count();
            })
            .after(paint),
        );
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Changes>().0, 0);
        app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
        app.update();
        assert!(app.world().resource::<Changes>().0 > 0);
    }

    #[test]
    fn unchanged_minimap_rulers_do_not_invalidate_font_layout() {
        #[derive(Resource, Default)]
        struct FontChanges(usize);
        let mut app = paint_app();
        app.init_resource::<FontChanges>().add_systems(
            Update,
            (|fonts: Query<(), (With<Node>, Changed<TextFont>)>,
              mut count: ResMut<FontChanges>| {
                count.0 = fonts.iter().count();
            })
            .after(paint),
        );
        app.update(); // Initialize the change reader.
        app.update();
        assert_eq!(app.world().resource::<FontChanges>().0, 0);
        app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
        app.update();
        assert!(app.world().resource::<FontChanges>().0 > 0);
        app.update();
        assert_eq!(app.world().resource::<FontChanges>().0, 0);
    }

    #[test]
    fn painting_reuses_one_mesh_and_a_fixed_text_inventory() {
        let mut app = paint_app();
        let mesh = app.world().resource::<Canvas>().mesh.clone();
        for setting in -1..=3 {
            app.world_mut().resource_mut::<Preferences>().minimap_size = setting;
            app.update();
            let assets = app.world().resource::<Assets<Mesh>>();
            assert_eq!(assets.len(), 1);
            assert!(assets.get(&mesh).unwrap().count_vertices() < 4000);
            let mut nodes = app.world_mut().query::<&Node>();
            assert_eq!(nodes.iter(app.world()).count(), FULL_LEVEL_CELLS * 2 + 3);
            let snapshot = |app: &mut App| {
                let mut nodes = app
                    .world_mut()
                    .query::<(&Node, &Transform, Option<&Text2d>, &Visibility)>();
                nodes
                    .iter(app.world())
                    .map(|(node, t, text, v)| {
                        (
                            matches!(node, Node::Hint | Node::Target),
                            *t,
                            text.map(|t| t.0.clone()),
                            *v,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            let expected = snapshot(&mut app);
            let expected_mesh = format!(
                "{:?}",
                app.world().resource::<Assets<Mesh>>().get(&mesh).unwrap()
            );
            for hidden in [true, false] {
                app.world_mut()
                    .resource_mut::<Preferences>()
                    .controls_hidden = hidden;
                app.update();
                let expected_nodes: Vec<_> = expected
                    .iter()
                    .cloned()
                    .map(|(footer, mut t, text, v)| {
                        if hidden && footer {
                            t.scale = Vec3::ZERO;
                        }
                        (footer, t, text, v)
                    })
                    .collect();
                assert_eq!(
                    snapshot(&mut app),
                    expected_nodes,
                    "Tab must hide only minimap footer text"
                );
                assert_eq!(
                    format!(
                        "{:?}",
                        app.world().resource::<Assets<Mesh>>().get(&mesh).unwrap()
                    ),
                    expected_mesh,
                    "Tab changed minimap geometry"
                );
            }
        }
        app.world_mut().resource_mut::<Game>().mode = Mode::Hub;
        app.update();
        let mut nodes = app.world_mut().query_filtered::<&Transform, With<Node>>();
        assert!(nodes.iter(app.world()).all(|t| t.scale == Vec3::ZERO));
    }

    #[test]
    fn map_trace_grows_before_arrival_and_survives_interrupt_resize_and_control_hiding() {
        use crate::motion::{Direction, STEP_SECONDS};
        let mut app = paint_app();
        let mesh = app.world().resource::<Canvas>().mesh.clone();
        let snapshot = |app: &App| {
            let grid = cached_grid(app.world().resource::<Canvas>());
            trace_positions(app.world().resource::<Assets<Mesh>>().get(&mesh).unwrap())
                .into_iter()
                .map(|point| {
                    (point - grid.cell(grid.view.min)) / grid.pitch
                        + relative(grid.view.min, [0, 0])
                })
                .collect::<Vec<_>>()
        };
        let initial = snapshot(&app);
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            motion.tick(
                0.0,
                &[Direction::Up],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
            motion.tick(
                STEP_SECONDS * 0.25,
                &[],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
        }
        app.update();
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        assert!(
            app.world()
                .resource::<Canvas>()
                .cached
                .as_ref()
                .unwrap()
                .tip
                .is_some()
        );
        let growing = snapshot(&app);
        assert!(
            growing.len() > initial.len(),
            "map must grow before the integer landing"
        );
        app.world_mut().resource_mut::<Motion>().interrupt();
        app.update();
        assert_eq!(
            app.world().resource::<Motion>().position(),
            Position::whole([0, 0]).advance([0, 1])
        );
        assert!(
            app.world()
                .resource::<Canvas>()
                .cached
                .as_ref()
                .unwrap()
                .tip
                .is_none()
        );
        let stopped = snapshot(&app);
        assert_eq!(stopped.len(), growing.len());
        let tip_y = |points: &[Vec2]| points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            (tip_y(&stopped) - tip_y(&growing) - (0.5 - 0.15625)).abs() < 0.0001,
            "the minimap trace must extend from the animated tip to the midpoint"
        );
        for setting in -1..=3 {
            for hidden in [true, false] {
                let mut prefs = app.world_mut().resource_mut::<Preferences>();
                prefs.minimap_size = setting;
                prefs.controls_hidden = hidden;
                app.update();
                assert_eq!(snapshot(&app).len(), stopped.len());
                assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
            }
        }
        // Exercise the real re-entry boundary, not a manual cache bump. It can
        // reuse the same cells and dimensions, but must not restore old ink.
        app.world_mut().resource_mut::<Preferences>().minimap_size = 0;
        use bevy::ecs::system::RunSystemOnce;
        app.world_mut()
            .run_system_once(
                |levels: Res<Levels>,
                 mut game: ResMut<Game>,
                 mut motion: ResMut<Motion>,
                 mut mission: ResMut<Mission>| {
                    game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                },
            )
            .unwrap();
        app.update();
        assert_eq!(snapshot(&app), initial);
        let cache = app.world().resource::<Canvas>().cached.as_ref().unwrap();
        assert_eq!(cache.scene, app.world().resource::<Game>().revision);
        assert_eq!(cache.ink, 0);
        assert!(cache.tip.is_none());
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
    }

    #[test]
    fn animated_marker_matches_the_growing_line_in_all_directions_even_during_long_boosts() {
        use crate::motion::Direction;
        let mut app = paint_app();
        for origin in [[0, 0], [i64::MAX - 5000, i64::MIN + 5000]] {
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
                for speed in [1, 16, 301, 999] {
                    for phase in [0.25, 0.5, 0.75] {
                        let mut motion = Motion::new(Terrain::empty());
                        motion.cell = origin;
                        motion.add_speed(speed - 1);
                        let presses: Vec<_> = Direction::ALL
                            .into_iter()
                            .filter(|d| {
                                let delta = d.delta();
                                delta.x != 0.0 && delta.x as i64 == direction[0]
                                    || delta.y != 0.0 && delta.y as i64 == direction[1]
                            })
                            .collect();
                        motion.tick(0.0, &presses, [false; 4], true, false, Vec2::splat(1000.0));
                        let seconds = motion.step_seconds() * phase;
                        crate::motion::advance_frames(
                            &mut motion,
                            seconds,
                            false,
                            Vec2::splat(1000.0),
                        );
                        app.insert_resource(motion);
                        app.world_mut().resource_mut::<Mission>().target = offset(origin, [3, 0]);
                        app.update();
                        let motion = app.world().resource::<Motion>();
                        let canvas = app.world().resource::<Canvas>();
                        let key = canvas.cached.as_ref().unwrap();
                        let grid = cached_grid(canvas);
                        let end = motion.trace_tip(key.view.min).unwrap().1;
                        let expected = grid.cell(key.view.min) + end * grid.pitch;
                        let mesh = app
                            .world()
                            .resource::<Assets<Mesh>>()
                            .get(&canvas.mesh)
                            .unwrap();
                        assert!(
                            marker_center(mesh).distance(expected) < 0.001,
                            "marker left behind: {origin:?}, {direction:?}, {speed}, {phase}"
                        );
                        let radius = (grid.pitch * 0.27).clamp(3.0, 7.0);
                        let rect = grid.rectangle();
                        assert!((expected - Vec2::splat(radius)).cmpge(rect.min).all());
                        assert!((expected + Vec2::splat(radius)).cmple(rect.max).all());
                        assert!(
                            expected.distance(grid.rectangle().center()) < 0.001,
                            "the Journey camera must follow continuously, not reframe at arrival"
                        );
                        assert_eq!(
                            motion.cell, origin,
                            "rendering must not advance logical cells"
                        );
                        assert_eq!(motion.moves(), 1);
                        assert!(motion.landings().is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn local_camera_translation_is_continuous_through_rebases_chaining_and_arrival() {
        use crate::motion::{Direction, STEP_SECONDS};
        for origin in [[0, 0], [i64::MAX - 5000, i64::MIN + 5000]] {
            let mut motion = Motion::new(Terrain::empty());
            motion.cell = origin;
            let mut previous = MapGrid::following(&motion, None, 300.0);
            let mut focus = relative(motion.cell, origin);
            for (speed, presses) in [
                (1, vec![Direction::Right]),
                (16, vec![Direction::Up]),
                (999, vec![Direction::Right]),
                (1, vec![Direction::Left, Direction::Down]),
            ] {
                motion.add_speed(speed - 1);
                motion.tick(0.0, &presses, [false; 4], true, false, Vec2::splat(1000.0));
                let mut frames = 0;
                while motion.moving() {
                    let dt = motion.remaining_seconds().min(1.0 / 120.0);
                    motion.tick(dt, &[], [false; 4], true, false, Vec2::splat(1000.0));
                    let grid = MapGrid::following(&motion, None, 300.0);
                    let next = motion
                        .trace_tip(origin)
                        .map_or_else(|| relative(motion.cell, origin), |(_, end)| end);
                    let delta = grid.cell(origin) - previous.cell(origin);
                    assert!(
                        (delta + (next - focus) * grid.pitch).abs().max_element() < 0.003,
                        "camera jumped at rebase/arrival: {speed}, frame {frames}, delta {delta:?}"
                    );
                    assert!(
                        grid.rectangle().center().distance(
                            grid.cell(grid.view.min)
                                + motion.trace_tip(grid.view.min).map_or_else(
                                    || relative(motion.cell, grid.view.min),
                                    |(_, end)| end
                                ) * grid.pitch
                        ) < 0.001
                    );
                    previous = grid;
                    focus = next;
                    frames += 1;
                    assert!(frames <= 170);
                }
                let idle = MapGrid::following(&motion, None, 300.0);
                motion.tick(
                    STEP_SECONDS * 0.1,
                    &[],
                    [false; 4],
                    true,
                    false,
                    Vec2::splat(1000.0),
                );
                assert!(
                    MapGrid::following(&motion, None, 300.0)
                        .cell(origin)
                        .distance(idle.cell(origin))
                        < 0.001,
                    "there must not be a post-arrival camera catch-up"
                );
            }
        }
    }

    #[test]
    fn fractional_tiles_fill_the_fixed_viewport_without_bleeding_or_gaps() {
        for side in [260.0, 300.0, 420.0] {
            for scroll in [
                Vec2::new(0.49, -0.49),
                Vec2::new(-0.49, 0.49),
                Vec2::new(0.2, 0.3),
            ] {
                let grid = MapGrid {
                    scroll,
                    ..MapGrid::new(View::new([0, 0], None), side)
                };
                let rect = grid.rectangle();
                let mut g = Geometry {
                    clip: Some(rect),
                    ..default()
                };
                for x in -1..=grid.view.width as i64 {
                    for y in -1..=grid.view.height as i64 {
                        let tile = grid.tile(offset(grid.view.min, [x, y]));
                        g.rect(tile.min, tile.max, WALL);
                    }
                }
                let area: f64 = g
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|t| {
                        let point = |i: u32| {
                            Vec2::new(g.positions[i as usize][0], g.positions[i as usize][1])
                                .as_dvec2()
                        };
                        (point(t[1]) - point(t[0]))
                            .perp_dot(point(t[2]) - point(t[0]))
                            .abs()
                            * 0.5
                    })
                    .sum();
                assert!(
                    (area - f64::from(rect.width()) * f64::from(rect.height())).abs() < 0.05,
                    "fractional pan leaves gaps or overlap: {area}"
                );
                assert!(g.positions.iter().all(|p| {
                    let p = Vec2::new(p[0], p[1]);
                    p.is_finite()
                        && p.cmpge(rect.min - Vec2::splat(0.001)).all()
                        && p.cmple(rect.max + Vec2::splat(0.001)).all()
                }));
            }
        }
    }

    #[test]
    fn custom_level_camera_clamps_continuously_at_authored_edges() {
        use crate::motion::Direction;
        let bounds = [[-1, -63], [62, 0]];
        let mut motion = Motion::new(Terrain::empty());
        motion.cell = [0, -1];
        motion.add_speed(59);
        motion.tick(
            0.0,
            &[Direction::Right, Direction::Down],
            [false; 4],
            true,
            false,
            Vec2::splat(1000.0),
        );
        while motion.moving() {
            motion.tick(
                1.0 / 120.0,
                &[],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
            let grid = MapGrid::following(&motion, Some(bounds), 300.0);
            let min = relative(grid.view.min, [0, 0]) + grid.scroll;
            assert!(min.cmpge(Vec2::new(-1.0, -63.0)).all());
            assert!(min.cmple(Vec2::new(44.0, -18.0)).all());
        }
    }

    #[test]
    #[should_panic(expected = "mini-Vimmer is not at the growing trail endpoint")]
    fn gpu_sync_check_rejects_trace_pixels_without_the_marker() {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let app = paint_app();
        let image = Image::new_fill(
            Extent3d {
                width: 960,
                height: 640,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &art::BODY_INK.to_srgba().to_u8_array(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        verify_marker_pixels(
            &image,
            Vec2::new(960.0, 640.0),
            app.world().resource::<Motion>(),
            app.world().resource::<Game>(),
            app.world().resource::<Levels>(),
            app.world().resource::<Preferences>(),
            [4, 0],
        );
    }

    #[test]
    #[should_panic(expected = "minimap crosshair does not share the rendered marker")]
    fn gpu_sync_check_rejects_a_marker_without_the_public_tip_crosshair() {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let app = paint_app();
        let image = Image::new_fill(
            Extent3d {
                width: 960,
                height: 640,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &INK.to_srgba().to_u8_array(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        verify_marker_pixels(
            &image,
            Vec2::new(960.0, 640.0),
            app.world().resource::<Motion>(),
            app.world().resource::<Game>(),
            app.world().resource::<Levels>(),
            app.world().resource::<Preferences>(),
            [4, 0],
        );
    }

    #[test]
    fn marker_snaps_with_reduced_motion_and_interruptions_not_to_old_ink_tips() {
        use crate::motion::{Direction, STEP_SECONDS};
        let mut app = paint_app();
        for reduced in [false, true] {
            let mut motion = Motion::new(Terrain::empty());
            motion.tick(
                0.0,
                &[Direction::Up],
                [false; 4],
                true,
                reduced,
                Vec2::splat(1000.0),
            );
            motion.tick(
                STEP_SECONDS * 0.4,
                &[],
                [false; 4],
                true,
                reduced,
                Vec2::splat(1000.0),
            );
            app.insert_resource(motion);
            app.update();
            {
                let motion = app.world().resource::<Motion>();
                let canvas = app.world().resource::<Canvas>();
                let key = canvas.cached.as_ref().unwrap();
                let grid = cached_grid(canvas);
                let expected = grid.cell(key.view.min)
                    + motion.trace_tip(key.view.min).unwrap().1 * grid.pitch;
                assert!(
                    marker_center(
                        app.world()
                            .resource::<Assets<Mesh>>()
                            .get(&canvas.mesh)
                            .unwrap()
                    )
                    .distance(expected)
                        < 0.001
                );
            }
            app.world_mut().resource_mut::<Motion>().interrupt();
            app.update();
            let motion = app.world().resource::<Motion>();
            assert_eq!(motion.cell, if reduced { [0, 1] } else { [0, 0] });
            let fraction = if reduced { Vec2::ZERO } else { Vec2::Y * 0.5 };
            assert_eq!(motion.exact_position().fraction(), fraction);
            let canvas = app.world().resource::<Canvas>();
            let grid = cached_grid(canvas);
            assert!(
                marker_center(
                    app.world()
                        .resource::<Assets<Mesh>>()
                        .get(&canvas.mesh)
                        .unwrap()
                )
                .distance(grid.point(MapPoint::new(motion.cell, fraction)))
                    < 0.001
            );
        }
    }

    #[test]
    fn off_map_target_markers_are_finite_and_stay_inside_the_grid() {
        let grid = MapGrid::new(View::new([0, 0], None), 300.0);
        for target in [[20, 30], [-100, 3], [i64::MAX, i64::MIN]] {
            let (point, angle) = grid.edge(target);
            assert!(point.is_finite() && angle.is_finite());
            assert!(point.x >= grid.origin.x && point.x <= grid.origin.x + grid.pitch * 19.0);
            assert!(point.y <= grid.origin.y && point.y >= grid.origin.y - grid.pitch * 19.0);
        }
    }
    #[test]
    fn normal_footer_owns_edge_hold_hints_in_all_modes_and_obeys_panel_and_tab() {
        let mut app = paint_app();
        for mode in [Mode::Journey, Mode::Level(0), Mode::Canvas] {
            app.world_mut().resource_mut::<Game>().mode = mode;
            for setting in -1..=3 {
                app.world_mut().resource_mut::<Preferences>().minimap_size = setting;
                app.update();
                let mut q = app.world_mut().query::<(&Node, &Text2d, &Transform)>();
                let (_, text, t) = q
                    .iter(app.world())
                    .find(|(n, ..)| matches!(n, Node::Hint))
                    .unwrap();
                assert_eq!(
                    text.0,
                    if setting == 3 {
                        "hold + / full map   - / smaller"
                    } else if setting == -1 {
                        "+ / larger   hold - / hide map"
                    } else {
                        "+ / larger   - / smaller"
                    }
                );
                assert_ne!(t.scale, Vec3::ZERO);
                let rectangle = panel(
                    Vec2::new(960.0, 640.0),
                    setting,
                    app.world().resource::<Game>().mode,
                )
                .unwrap();
                let camera = app.world().resource::<Motion>().pose(false).camera;
                let grid = cached_grid(app.world().resource::<Canvas>());
                let grid_bottom = rectangle.max.y + grid.rectangle().min.y;
                let middle = (grid_bottom + rectangle.min.y + PANEL_RIM) * 0.5;
                let hint = t.translation.truncate() - camera;
                assert!((hint.x - rectangle.min.x - 12.0).abs() < 0.001);
                if mode.has_mission() {
                    let (_, _, target) = q
                        .iter(app.world())
                        .find(|(node, ..)| matches!(node, Node::Target))
                        .unwrap();
                    let target_y = target.translation.y - camera.y;
                    assert!((target_y - hint.y - FOOTER_ROW_SPACING).abs() < 0.001);
                    assert!(((target_y + hint.y) * 0.5 - middle).abs() < 0.001);
                } else {
                    assert!((hint.y - middle).abs() < 0.001);
                }
            }
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = true;
            app.update();
            let mut q = app.world_mut().query::<(&Node, &Transform)>();
            assert_eq!(
                q.iter(app.world())
                    .find(|(n, _)| matches!(n, Node::Hint))
                    .unwrap()
                    .1
                    .scale,
                Vec3::ZERO
            );
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = false;
            app.world_mut()
                .resource_mut::<crate::map_view::MapState>()
                .active = true;
            app.update();
            let mut q = app.world_mut().query::<(&Node, &Transform)>();
            assert!(q.iter(app.world()).all(|(_, t)| t.scale == Vec3::ZERO));
            app.world_mut()
                .resource_mut::<crate::map_view::MapState>()
                .active = false;
        }
        let mut q = app.world_mut().query::<&mut Window>();
        q.single_mut(app.world_mut())
            .unwrap()
            .resolution
            .set(440.0, 320.0);
        app.update();
        let mut q = app.world_mut().query::<(&Node, &Transform)>();
        assert!(q.iter(app.world()).all(|(_, t)| t.scale == Vec3::ZERO));
    }
    #[test]
    fn pen_up_public_endpoint_invalidates_fixed_layout_marker_rulers_without_ink() {
        use crate::command::{Command, CommandInput};
        use crate::motion::{Direction, MotionMode};
        for finite in [false, true] {
            let mut app = paint_app();
            if finite {
                app.world_mut().resource_mut::<Game>().mode = Mode::Level(0);
            }
            let mut motion = Motion::new(Terrain::empty());
            let input = Command::ReverseInk.input(&mut motion);
            motion.handle_input(input, 0.0, true, MotionMode::Full, Vec2::new(960.0, 640.0));
            motion.handle_input(
                CommandInput {
                    presses: vec![Direction::Right],
                    ..default()
                },
                0.0,
                true,
                MotionMode::Full,
                Vec2::new(960.0, 640.0),
            );
            let revision = motion.ink.revision();
            app.insert_resource(motion);
            let mut previous = None;
            for _ in 0..3 {
                app.world_mut().resource_mut::<Motion>().tick_mode(
                    0.03,
                    &[],
                    [false; 4],
                    true,
                    MotionMode::Full,
                    Vec2::new(960.0, 640.0),
                );
                app.update();
                let m = app.world().resource::<Motion>();
                assert!(m.trace_tip([0, 0]).is_none());
                assert_eq!(m.ink.revision(), revision);
                let public = public_player(m);
                assert_ne!(Some(public), previous);
                previous = Some(public);
                let canvas = app.world().resource::<Canvas>();
                let key = canvas.cached.as_ref().unwrap();
                assert_eq!(key.public_point, public);
                assert!(key.tip.is_none());
                let grid = cached_grid(canvas);
                let mesh = app
                    .world()
                    .resource::<Assets<Mesh>>()
                    .get(&canvas.mesh)
                    .unwrap();
                assert!(marker_center(mesh).distance(grid.point(public)) < 0.001);
                // Zero is always phased to the same public point as the marker.
                for axis in 0..2 {
                    let first = grid.ruler_tick(public, axis, 0).0;
                    let (offset, point) = grid.ruler_tick(public, axis, (-first) as usize);
                    assert_eq!(offset, 0);
                    assert!((point - grid.point(public)[axis]).abs() < 0.001);
                }
            }
        }
    }
}
