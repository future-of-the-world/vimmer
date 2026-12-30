//! Bounded terrain rendering and quiet mission guidance, all relative to Motion's origin.

use crate::{
    Preferences, art,
    buffer::TextBuffer,
    game::{Game, HUB_ENTRY, Mode, PORTALS},
    level::Levels,
    minimap,
    mission::{Mission, duration_label},
    motion::{CELL, Motion},
    world::{Cell, Position, offset, relative},
};
use bevy::{prelude::*, sprite::Anchor, text::FontSize, window::PrimaryWindow};

const PANEL_FONT_SIZE: f32 = 14.0;
pub(crate) const HEADER_FONT_SIZE: f32 = 12.0;
pub(crate) const HEADER_TOP_ROW: f32 = 29.0;

const PAPER: Color = Color::srgb_u8(0xD4, 0xD6, 0xD1);
const INK: Color = Color::srgb_u8(0x42, 0x49, 0x40);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorldNode {
    Goal,
    GoalFill,
    Completion,
    Compass,
    CanvasPointer,
    Halo,
    MissionLabel,
    MissionCoordinates,
    Clock,
    ModeLabel,
    HubTile,
    HubLabel,
    PortalTile(Cell),
    PortalLabel(Cell),
    PortalArrow(Cell),
    PortalHalo(Cell),
}

impl WorldNode {
    fn read_only_header(&self) -> bool {
        matches!(
            self,
            Self::MissionLabel | Self::MissionCoordinates | Self::Clock | Self::ModeLabel
        )
    }
}

// Identity parents preserve geometry and each child's own visibility. Only these
// parents own covered-world admission; HUD/fullmap remain independent.
#[derive(Component)]
pub(crate) struct WorldLayer;

pub(crate) fn world_layer(commands: &mut Commands) -> Entity {
    commands
        .spawn((WorldLayer, Transform::default(), Visibility::Inherited))
        .id()
}

pub(crate) fn world_visibility(
    map: Res<crate::map_view::MapState>,
    mut layers: Query<&mut Visibility, With<WorldLayer>>,
) {
    let next = if map.active {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut layers {
        visibility.set_if_neq(next);
    }
}

#[derive(Resource)]
pub(crate) struct Scenery {
    entities: [Entity; 2],
    body: Handle<Mesh>,
    detail: Handle<Mesh>,
    completion_material: Handle<ColorMaterial>,
    cached: Option<(u64, Cell, [i32; 4])>,
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    // Bevy 0.19 needs nonempty GPU buffers even for absent scenery. Keep valid
    // placeholders hidden, as the ink renderer does, instead of uploading an
    // empty mesh when entering Canvas or viewing an obstacle-free region.
    let layer = world_layer(commands);
    let body = meshes.add(art::blocks_mesh(&[Vec2::ZERO], false));
    let detail = meshes.add(art::blocks_mesh(&[Vec2::ZERO], true));
    let body_entity = commands
        .spawn((
            Mesh2d(body.clone()),
            MeshMaterial2d(materials.add(Color::srgb_u8(0x7B, 0x82, 0x79))),
            Transform::from_xyz(0.0, 0.0, 2.0),
            Visibility::Hidden,
            ChildOf(layer),
        ))
        .id();
    let detail_entity = commands
        .spawn((
            Mesh2d(detail.clone()),
            MeshMaterial2d(materials.add(Color::srgb_u8(0x99, 0x9F, 0x94))),
            Transform::from_xyz(0.0, 0.0, 2.1),
            Visibility::Hidden,
            ChildOf(layer),
        ))
        .id();
    let completion_material = materials.add(Color::srgba_u8(0x6A, 0x7B, 0x62, 0));
    commands.spawn((
        WorldNode::Completion,
        ChildOf(layer),
        Mesh2d(meshes.add(Circle::new(35.0).to_ring(1.5))),
        MeshMaterial2d(completion_material.clone()),
        Transform::default(),
    ));
    commands.insert_resource(Scenery {
        entities: [body_entity, detail_entity],
        body,
        detail,
        completion_material,
        cached: None,
    });
    commands.spawn((
        WorldNode::Goal,
        ChildOf(layer),
        Mesh2d(meshes.add(art::target_mesh())),
        MeshMaterial2d(materials.add(Color::srgb_u8(0x6A, 0x7B, 0x62))),
        Transform::default(),
    ));
    commands.spawn((
        WorldNode::GoalFill,
        ChildOf(layer),
        Mesh2d(meshes.add(Rectangle::new(76.0, 76.0))),
        MeshMaterial2d(materials.add(Color::srgba_u8(0xA0, 0xB0, 0x94, 75))),
        Transform::default(),
    ));
    commands.spawn((
        WorldNode::CanvasPointer,
        ChildOf(layer),
        Mesh2d(meshes.add(minimap::fullmap::pointer_mesh())),
        MeshMaterial2d(materials.add(Color::WHITE)),
        Transform::from_scale(Vec3::ZERO),
    ));
    commands.spawn((
        WorldNode::Compass,
        ChildOf(layer),
        Mesh2d(meshes.add(art::arrow_mesh())),
        MeshMaterial2d(materials.add(INK)),
        Transform::default(),
    ));
    commands.spawn((
        WorldNode::Halo,
        ChildOf(layer),
        Mesh2d(meshes.add(Circle::new(14.0))),
        MeshMaterial2d(materials.add(PAPER)),
        Transform::default(),
    ));
    for node in [
        WorldNode::MissionLabel,
        WorldNode::MissionCoordinates,
        WorldNode::Clock,
        WorldNode::ModeLabel,
    ] {
        let font_size = if matches!(
            node,
            WorldNode::Clock | WorldNode::ModeLabel | WorldNode::MissionCoordinates
        ) {
            HEADER_FONT_SIZE
        } else {
            PANEL_FONT_SIZE
        };
        commands.spawn((
            node,
            Text2d::new(""),
            TextFont {
                font_size: FontSize::Px(font_size),
                ..default()
            },
            TextColor(INK),
            if matches!(node, WorldNode::ModeLabel) {
                Anchor::CENTER_RIGHT
            } else {
                Anchor::CENTER_LEFT
            },
            Transform::default(),
        ));
    }
    commands.spawn((
        WorldNode::HubTile,
        ChildOf(layer),
        Mesh2d(meshes.add(art::hub_mesh())),
        MeshMaterial2d(materials.add(INK)),
        Transform::default(),
    ));
    commands.spawn((
        WorldNode::HubLabel,
        ChildOf(layer),
        Text2d::new("hub / 0:0"),
        TextFont {
            font_size: FontSize::Px(PANEL_FONT_SIZE),
            ..default()
        },
        TextColor(INK),
        Anchor::CENTER,
        Transform::default(),
    ));
    for (_, cell, label) in PORTALS {
        commands.spawn((
            WorldNode::PortalTile(cell),
            ChildOf(layer),
            Mesh2d(meshes.add(art::target_mesh())),
            MeshMaterial2d(materials.add(Color::srgb_u8(0x6A, 0x7B, 0x62))),
            Transform::default(),
        ));
        commands.spawn((
            WorldNode::PortalLabel(cell),
            ChildOf(layer),
            Text2d::new(label),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(INK),
            Anchor::CENTER,
            Transform::default(),
        ));
        commands.spawn((
            WorldNode::PortalArrow(cell),
            ChildOf(layer),
            Mesh2d(meshes.add(art::arrow_mesh())),
            MeshMaterial2d(materials.add(INK)),
            Transform::default(),
        ));
        commands.spawn((
            WorldNode::PortalHalo(cell),
            ChildOf(layer),
            Mesh2d(meshes.add(Circle::new(14.0))),
            MeshMaterial2d(materials.add(PAPER)),
            Transform::default(),
        ));
    }
}

/// Right-align each signed axis independently in columns shared by both HUD rows.
/// Three characters reserve space for a sign and two digits; larger coordinates
/// expand the corresponding column equally for the current and target rows.
#[cfg(test)]
pub fn aligned_coordinates(cell: Cell, current: Cell, target: Cell) -> String {
    aligned_position(Position::whole(cell), Position::whole(current), target)
}

pub fn aligned_position(position: Position, current: Position, target: Cell) -> String {
    let widths: [usize; 2] = std::array::from_fn(|axis| {
        current
            .axis_label(axis)
            .len()
            .max(target[axis].to_string().len())
            .max(3)
    });
    format!(
        "{:>x_width$}:{:>y_width$}",
        position.axis_label(0),
        position.axis_label(1),
        x_width = widths[0],
        y_width = widths[1]
    )
}

fn remaining_distance(position: Position, target: Cell) -> String {
    // i128 preserves the half bit even at world-coordinate extremes.
    let halves = (0..2)
        .map(|axis| {
            (i128::from(target[axis].wrapping_sub(position.cell[axis])) * 2
                - i128::from(position.half[axis]))
            .unsigned_abs()
        })
        .max()
        .unwrap();
    if halves.is_multiple_of(2) {
        (halves / 2).to_string()
    } else {
        format!("{}.5", halves / 2)
    }
}

/// Grow gently above the default window height, capped at 25% enlargement.
/// Logical pixels already account for monitor DPI; preserve at least 440
/// design pixels of width so text cannot crowd narrow, tall windows.
pub fn ui_scale(size: Vec2) -> f32 {
    (1.0 + (size.y - 640.0) / 3200.0)
        .min(size.x / 440.0)
        .clamp(1.0, 1.25)
}

pub fn compact_footer(size: Vec2) -> bool {
    size.x / ui_scale(size) < 760.0
}

pub fn header_height(size: Vec2) -> f32 {
    94.0 * ui_scale(size)
}

pub fn footer_height(size: Vec2) -> f32 {
    let height = if compact_footer(size) { 124.0 } else { 122.0 };
    (height + if size.y < 360.0 { 0.0 } else { 20.0 }) * ui_scale(size)
}

pub fn header_position(size: Vec2, left: f32, row: f32) -> Vec2 {
    Vec2::new(-size.x * 0.5, size.y * 0.5) + Vec2::new(left, -row) * ui_scale(size)
}

pub fn footer_position(size: Vec2, left: f32, row: f32) -> Vec2 {
    -size * 0.5 + Vec2::new(left, row) * ui_scale(size)
}

/// Both coordinate rows share the same scaled column and per-axis alignment.
pub fn current_coordinate_position(size: Vec2, mode: Mode) -> Vec2 {
    if mode.has_mission() {
        coordinate_position(size, HEADER_TOP_ROW)
    } else {
        header_position(size, 24.0, HEADER_TOP_ROW)
    }
}

pub fn coordinate_position(size: Vec2, row: f32) -> Vec2 {
    header_position(size, 108.0, row)
}

pub(crate) fn hold_progress_label(label: &str, percent: f64) -> String {
    // The HUD uses a monospaced font. Reserve the same three digit columns at every step.
    format!("{label} {percent:>3.0}%")
}

/// The cycle notes and the G, M, and Tab controls share a footer column.
/// The nesting note moves up to make room for the depth; persistent rows never shift.
pub fn footer_text_scale(size: Vec2) -> f32 {
    // Footer rows must still leave room for Vimmy at the 320px minimum height.
    if size.y < 360.0 { 0.8 } else { 1.0 }
}

/// Esc and Del occupy footer rows only in modes that support them. Canvas
/// inserts the pen row above Tab and, on web, export and text above sound.
pub struct FooterLayout {
    origin: Vec2,
    step: f32,
    tab_row: i32,
    navigation: [Vec2; 3],
    has_pen: bool,
    pub text_scale: f32,
}

impl FooterLayout {
    // Each width includes the paper padding and the gap before the next hint.
    pub const ZOOM_WIDTH: f32 = 102.0;
    pub const PAN_WIDTH: f32 = 90.0;
    pub const FOLLOW_WIDTH: f32 = 84.0;

    pub fn for_game(size: Vec2, game: Option<&Game>) -> Self {
        Self::new(
            size,
            game.map_or(Mode::Hub, |game| game.mode),
            game.is_some_and(Game::can_return_to_hub),
        )
    }

    pub fn new(size: Vec2, mode: Mode, can_return_to_hub: bool) -> Self {
        let text_scale = if mode.holds_to_hub() {
            if size.y < 360.0 { 0.7 } else { 0.85 }
        } else {
            footer_text_scale(size)
        };
        // New Canvas shortcuts grow the menu upward, not at the expense of legibility.
        let spacing_scale = if mode == Mode::Canvas {
            if size.y < 360.0 { 0.64 } else { 0.75 }
        } else {
            text_scale
        };
        let scale = ui_scale(size);
        let step = 20.0 * scale * spacing_scale;
        let bottom = footer_position(size, size.x / scale - 176.0, 12.0);
        let follow = footer_position(size, size.x / scale - 16.0 - Self::FOLLOW_WIDTH, 12.0);
        let pan = follow - Vec2::X * Self::PAN_WIDTH * scale;
        let zoom = pan - Vec2::X * Self::ZOOM_WIDTH * scale;
        // Keep the original stack when the strip would touch the movement controls.
        let controls_right = if compact_footer(size) {
            minus_half_position(size).x + 40.0 * scale
        } else {
            crate::hud::directions_slot(size).max.x
        };
        let (origin, navigation) = if mode != Mode::Canvas {
            (bottom, [bottom; 3])
        } else if zoom.x >= controls_right + 12.0 * scale {
            (bottom + Vec2::Y * (step + 8.0 * scale), [zoom, pan, follow])
        } else {
            let row = Vec2::Y * step;
            (
                bottom + row * 3.0,
                [bottom + row * 2.0, bottom + row, bottom],
            )
        };
        Self {
            origin,
            navigation,
            step,
            tab_row: i32::from(mode == Mode::Canvas) + i32::from(can_return_to_hub),
            has_pen: mode == Mode::Canvas,
            text_scale,
        }
    }

    /// Rows relative to Tab: Esc -1, sound 1, G 2, depth 3, nesting note 3/4.
    pub fn row(&self, relative_to_tab: i32) -> Vec2 {
        let inserted = 2 * i32::from(self.has_pen && relative_to_tab > 0)
            + 2 * i32::from(self.has_pen && Self::HAS_EXPORT && relative_to_tab >= 2);
        self.origin + Vec2::Y * self.step * (self.tab_row + relative_to_tab + inserted) as f32
    }

    // Exercise the web-specific footer in native layout tests too.
    pub(crate) const HAS_EXPORT: bool = cfg!(any(test, target_arch = "wasm32"));

    /// Top of the right-hand menu including the nested-cycle row and its paper.
    pub fn menu_top(&self) -> f32 {
        self.row(4).y + self.step * 0.5
    }

    pub fn export(&self) -> Vec2 {
        self.row(1) + Vec2::Y * self.step * 2.0
    }

    pub fn text(&self) -> Vec2 {
        self.row(1) + Vec2::Y * self.step
    }

    pub fn clear(&self) -> Vec2 {
        self.origin
    }

    pub fn zoom(&self) -> Vec2 {
        self.navigation[0]
    }

    pub fn pan(&self) -> Vec2 {
        self.navigation[1]
    }

    pub fn follow(&self) -> Vec2 {
        self.navigation[2]
    }

    pub fn pen(&self) -> Vec2 {
        self.link() + Vec2::Y * self.step
    }

    pub fn link(&self) -> Vec2 {
        self.origin + Vec2::Y * self.step * (self.tab_row + 1) as f32
    }
}

#[cfg(test)]
fn footer_step(size: Vec2) -> f32 {
    20.0 * ui_scale(size) * footer_text_scale(size)
}

#[cfg(test)]
pub fn cycle_start_position(size: Vec2, nested: bool) -> Vec2 {
    cycle_position(size) + Vec2::Y * if nested { footer_step(size) } else { 0.0 }
}

#[cfg(test)]
pub fn cycle_position(size: Vec2) -> Vec2 {
    controls_position(size) + Vec2::Y * footer_step(size) * 3.0
}

/// The persistent half-distance control sits beside the A/S/D charging row.
pub fn minus_half_position(size: Vec2) -> Vec2 {
    crate::speed_key_position(crate::SPEED_KEYS.len(), size)
}

#[cfg(test)]
pub fn hold_position(size: Vec2) -> Vec2 {
    cycle_position(size) - Vec2::Y * footer_step(size)
}

#[cfg(test)]
pub fn controls_position(size: Vec2) -> Vec2 {
    footer_position(size, size.x / ui_scale(size) - 176.0, 12.0)
}

#[cfg(test)]
pub fn sound_position(size: Vec2) -> Vec2 {
    controls_position(size) + Vec2::Y * footer_step(size)
}

fn clock_position(size: Vec2) -> Vec2 {
    header_position(size, 24.0, 73.0)
}

/// Keep the whole character in the playfield, away from header/footer overlays.
pub fn movement_frame(size: Vec2) -> (Vec2, Vec2) {
    let bottom = -size.y * 0.5 + footer_height(size) + 14.0;
    let top = size.y * 0.5 - header_height(size) - 74.0;
    (
        Vec2::new((size.x - 100.0).max(16.0), (top - bottom).max(16.0)),
        Vec2::new(0.0, (top + bottom) * 0.5),
    )
}

fn canvas_pointer(body: Vec2, size: Vec2, scale: f32) -> Option<(Vec2, Vec2)> {
    let viewport = Rect::from_center_size(Vec2::ZERO, size);
    let point = body / scale;
    // Keep the pointer hidden while any part of Vimmy is visible.
    if point.distance(point.clamp(viewport.min, viewport.max)) <= art::INK_RADIUS / scale {
        return None;
    }
    minimap::fullmap::edge_pointer(viewport, point)
}

/// The arrow meets a safe viewport edge, outside the text and direction controls.
fn guide(target: Vec2, size: Vec2) -> Option<(Vec2, f32)> {
    guide_reserved(target, size, None)
}

fn guide_reserved(target: Vec2, size: Vec2, minimap: Option<Rect>) -> Option<(Vec2, f32)> {
    let bottom = -size.y * 0.5 + footer_height(size) + 24.0;
    let top = size.y * 0.5 - header_height(size) - 24.0;
    let left = -size.x * 0.5 + 36.0;
    let right = minimap.map_or(-left, |r| r.min.x - 24.0);
    let half = Vec2::new(
        ((right - left) * 0.5).max(20.0),
        ((top - bottom) * 0.5).max(8.0),
    );
    let center = Vec2::new((left + right) * 0.5, (top + bottom) * 0.5);
    let delta = target - center;
    if delta.abs().cmple(half).all() {
        return None;
    }
    let t = (half.x / delta.x.abs().max(0.001)).min(half.y / delta.y.abs().max(0.001));
    Some((center + delta * t, delta.y.atan2(delta.x)))
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    motion: Res<Motion>,
    buffer: Option<Res<TextBuffer>>,
    mission: Res<Mission>,
    game: Res<Game>,
    levels: Res<Levels>,
    prefs: Res<Preferences>,
    window: Single<&Window, With<PrimaryWindow>>,
    map: Res<crate::map_view::MapState>,
    overlay: Option<Res<crate::map_view::SheetOverlay>>,
    mut cache: ResMut<Scenery>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut nodes: Query<(&WorldNode, &mut Transform, Option<&mut Text2d>)>,
    mut scenery: Query<&mut Visibility, Without<WorldNode>>,
) {
    let _span = crate::profile::span(crate::profile::Stage::ScenePaint);
    let size = Vec2::new(window.width(), window.height());
    let pose = crate::map_view::display_pose(Some(&map), motion.pose(prefs.motion.reduced()));
    let (center, scale) = crate::canvas_framing(&pose, Some(&map));
    let half = size * (0.5 * scale) + Vec2::splat(CELL);
    let min = center - half;
    let max = center + half;
    let bounds = [
        (min.x / CELL).floor() as i32,
        (max.x / CELL).ceil() as i32,
        ((min.y - 30.0) / CELL).floor() as i32,
        ((max.y - 30.0) / CELL).ceil() as i32,
    ];
    let terrain = motion.terrain();
    if !map.active && terrain.is_empty_layout() {
        // Canvas has no obstacles. At wide zoom, walking every visible cell
        // just to confirm that wastes work on each camera update.
        if cache.cached.take().is_some() {
            for entity in cache.entities {
                *scenery.get_mut(entity).expect("scenery entity") = Visibility::Hidden;
            }
        }
    } else if !map.active && cache.cached != Some((game.revision, pose.origin, bounds)) {
        let _span = crate::profile::span(crate::profile::Stage::WorldTerrain);
        let mut centers = Vec::new();
        for x in bounds[0]..=bounds[1] {
            for y in bounds[2]..=bounds[3] {
                if terrain.blocked(offset(pose.origin, [i64::from(x), i64::from(y)])) {
                    centers.push(Vec2::new(x as f32 * CELL, y as f32 * CELL + 30.0));
                }
            }
        }
        let visible = !centers.is_empty();
        if visible {
            *meshes.get_mut(&cache.body).expect("scenery mesh") = crate::profile::built(
                crate::profile::Stage::WorldTerrain,
                art::blocks_mesh(&centers, false),
            );
            *meshes.get_mut(&cache.detail).expect("scenery detail mesh") = crate::profile::built(
                crate::profile::Stage::WorldTerrain,
                art::blocks_mesh(&centers, true),
            );
        }
        for entity in cache.entities {
            *scenery.get_mut(entity).expect("scenery entity") = if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
        cache.cached = Some((game.revision, pose.origin, bounds));
    }
    let goal = relative(mission.target, pose.origin) * CELL + Vec2::Y * 30.0;
    let guidance = if !game.mode.has_mission() || map.active {
        None
    } else {
        guide_reserved(
            goal - pose.camera,
            size,
            minimap::panel(size, prefs.minimap_size, game.mode),
        )
    };
    let pulse = if prefs.motion.reduced() {
        1.0
    } else {
        1.0 + 0.025 * ((mission.elapsed % 3.2) as f32 * std::f32::consts::TAU / 3.2).sin()
            + 0.10 * (1.0 - mission.completion_age as f32 / 1.4).max(0.0)
    };
    for (node, mut transform, text) in &mut nodes {
        if map.active && !node.read_only_header() {
            continue;
        }
        match node {
            WorldNode::Goal | WorldNode::GoalFill => {
                transform.translation = goal.extend(if matches!(node, WorldNode::Goal) {
                    4.0
                } else {
                    3.0
                });
                transform.scale = if !game.mode.has_mission() {
                    Vec3::ZERO
                } else {
                    Vec3::new(pulse, pulse, 1.0)
                };
            }
            WorldNode::Completion => {
                if let Some(cell) = mission.last_landing
                    && game.mode.has_mission()
                    && mission.completion_age < 1.4
                    && !prefs.motion.reduced()
                {
                    let age = mission.completion_age as f32 / 1.4;
                    transform.translation =
                        (relative(cell, pose.origin) * CELL + Vec2::Y * 30.0).extend(4.5);
                    transform.scale = Vec3::splat(1.0 + 0.20 * age);
                    if let Some(mut material) = materials.get_mut(&cache.completion_material) {
                        material.color = Color::srgba(0.42, 0.48, 0.38, 0.45 * (1.0 - age));
                    }
                } else {
                    transform.scale = Vec3::ZERO;
                }
            }
            WorldNode::CanvasPointer => {
                let body = pose.ground + Vec2::Y * art::INK_RADIUS;
                if game.mode == Mode::Canvas
                    && map.canvas_parked()
                    && let Some((point, direction)) = canvas_pointer(body - center, size, scale)
                {
                    transform.translation = (center + point * scale).extend(105.0);
                    transform.rotation = Quat::from_rotation_z(direction.to_angle());
                    transform.scale = Vec3::splat(scale);
                } else {
                    transform.scale = Vec3::ZERO;
                }
            }
            WorldNode::Compass | WorldNode::Halo => {
                if let Some((point, angle)) = guidance {
                    let arrow = matches!(node, WorldNode::Compass);
                    transform.translation =
                        (pose.camera + point).extend(if arrow { 105.0 } else { 104.0 });
                    transform.rotation = Quat::from_rotation_z(if arrow { angle } else { 0.0 });
                    transform.scale = Vec3::splat(if arrow { 2.0 } else { 1.0 });
                } else {
                    transform.scale = Vec3::ZERO;
                }
            }
            WorldNode::ModeLabel => {
                if let Some(mut text) = text {
                    let label = if let Some(sheet) = &overlay {
                        sheet.label.into()
                    } else if game.mode == Mode::Canvas
                        && let Some(hint) = buffer
                            .as_ref()
                            .and_then(|buffer| buffer.speed_hint(&motion, prefs.motion))
                    {
                        hint
                    } else {
                        game.mode_label(&levels)
                    };
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                transform.translation = (pose.camera
                    + header_position(size, size.x / ui_scale(size) - 24.0, HEADER_TOP_ROW))
                .extend(101.0);
                transform.scale = Vec3::splat(ui_scale(size));
            }
            WorldNode::HubTile | WorldNode::HubLabel => {
                let label = matches!(node, WorldNode::HubLabel);
                let point = relative(HUB_ENTRY, pose.origin) * CELL
                    + Vec2::Y * (30.0 + if label { 52.0 } else { 0.0 });
                let screen = point - pose.camera;
                let clear_of_hud = !label
                    || (screen.y < size.y * 0.5 - header_height(size)
                        && screen.y > -size.y * 0.5 + footer_height(size));
                transform.translation = point.extend(if label { 6.0 } else { 4.0 });
                transform.scale = if game.mode == Mode::Journey && clear_of_hud {
                    Vec3::splat(if label { ui_scale(size) } else { 1.0 })
                } else {
                    Vec3::ZERO
                };
            }
            WorldNode::PortalTile(cell) | WorldNode::PortalLabel(cell) => {
                let label = matches!(node, WorldNode::PortalLabel(_));
                let point = relative(*cell, pose.origin) * CELL
                    + Vec2::Y * (30.0 + if label { 52.0 } else { 0.0 });
                transform.translation = point.extend(if label { 102.0 } else { 4.0 });
                transform.scale = if game.mode == Mode::Hub {
                    Vec3::splat(if label { ui_scale(size) } else { 1.0 })
                } else {
                    Vec3::ZERO
                };
            }
            WorldNode::PortalArrow(cell) | WorldNode::PortalHalo(cell) => {
                let point = relative(*cell, pose.origin) * CELL + Vec2::Y * 30.0 - pose.camera;
                if let Some((point, angle)) = (game.mode == Mode::Hub)
                    .then(|| guide(point, size))
                    .flatten()
                {
                    let arrow = matches!(node, WorldNode::PortalArrow(_));
                    transform.translation =
                        (pose.camera + point).extend(if arrow { 105.0 } else { 104.0 });
                    transform.rotation = Quat::from_rotation_z(if arrow { angle } else { 0.0 });
                    transform.scale = Vec3::splat(if arrow { 2.0 } else { 1.0 });
                } else {
                    transform.scale = Vec3::ZERO;
                }
            }
            WorldNode::MissionLabel => {
                if let Some(mut text) = text {
                    let label = match game.mode {
                        Mode::Hub | Mode::Canvas => "",
                        Mode::Journey | Mode::Level(_) => "mission",
                    };
                    if text.0 != label {
                        text.0 = label.into();
                    }
                }
                transform.translation =
                    (pose.camera + header_position(size, 24.0, 51.0)).extend(101.0);
                transform.scale = Vec3::splat(ui_scale(size));
            }
            WorldNode::MissionCoordinates | WorldNode::Clock => {
                let target = matches!(node, WorldNode::MissionCoordinates);
                let label = if game.mode == Mode::Hub || (target && game.mode == Mode::Canvas) {
                    String::new()
                } else if target {
                    let remaining = remaining_distance(motion.exact_position(), mission.target);
                    format!(
                        "{}   {:>3} {}",
                        aligned_position(
                            Position::whole(mission.target),
                            motion.exact_position(),
                            mission.target
                        ),
                        remaining,
                        if remaining == "1" { "cell" } else { "cells" }
                    )
                } else if let Some(status) = game.status(&levels, &motion) {
                    status
                } else {
                    let last = mission
                        .last_duration
                        .map_or_else(|| "--".into(), |s| format!("{s:.1}s"));
                    format!(
                        "time {}   last {last:>4}   moves {:>3}",
                        duration_label(mission.elapsed),
                        motion.moves()
                    )
                };
                if let Some(mut text) = text
                    && text.0 != label
                {
                    text.0 = label;
                }
                let position = if target {
                    coordinate_position(size, 51.0)
                } else {
                    clock_position(size)
                };
                transform.translation = (pose.camera + position).extend(101.0);
                transform.scale = Vec3::splat(ui_scale(size));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_pointer_tracks_offscreen_body_at_constant_screen_inset() {
        let size = Vec2::new(960.0, 640.0);
        for scale in [1.0, 4.0] {
            for d in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y] {
                let edge = d * size * 0.5;
                assert_eq!(canvas_pointer(edge * scale + d * 29.0, size, scale), None);
                let (point, direction) =
                    canvas_pointer(edge * scale + d * 31.0, size, scale).unwrap();
                assert!(point.distance(edge - d * 9.0) < 0.001);
                assert!(direction.distance(d) < 0.001);
            }
        }
    }

    #[test]
    fn hold_progress_reserves_three_digit_columns() {
        for (percent, field) in [(0.0, "  0%"), (10.0, " 10%"), (99.6, "100%")] {
            assert_eq!(
                hold_progress_label("hold", percent),
                format!("hold {field}")
            );
        }
    }

    #[test]
    fn mission_coordinates_match_the_mode_font_size_without_changing_the_clock() {
        let mut app = App::new();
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
        app.update();
        let mut query = app.world_mut().query::<(&WorldNode, &TextFont)>();
        let mut panels = 0;
        for (node, font) in query.iter(app.world()) {
            let expected = if matches!(
                node,
                WorldNode::Clock | WorldNode::ModeLabel | WorldNode::MissionCoordinates
            ) {
                HEADER_FONT_SIZE
            } else {
                PANEL_FONT_SIZE
            };
            assert_eq!(font.font_size, FontSize::Px(expected));
            panels += 1;
        }
        assert_eq!(panels, 5 + PORTALS.len());
    }

    #[test]
    fn canvas_scenery_keeps_nonempty_gpu_buffers_hidden_across_scene_changes() {
        let mut app = crate::tests::mode_app(Mode::Canvas);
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
        for mode in [Mode::Canvas, Mode::Hub, Mode::Canvas, Mode::Hub] {
            app.world_mut()
                .resource_scope(|world, mut game: Mut<Game>| {
                    world.resource_scope(|world, levels: Mut<Levels>| {
                        world.resource_scope(|world, mut motion: Mut<Motion>| {
                            game.enter(
                                mode,
                                &levels,
                                &mut motion,
                                &mut world.resource_mut::<Mission>(),
                            );
                        });
                    });
                });
            crate::tests::advance(&mut app, 0.0);
            let cache = app.world().resource::<Scenery>();
            let meshes = app.world().resource::<Assets<Mesh>>();
            for (entity, mesh) in cache.entities.iter().zip([&cache.body, &cache.detail]) {
                assert!(meshes.get(mesh).unwrap().count_vertices() > 3);
                assert!(!meshes.get(mesh).unwrap().indices().unwrap().is_empty());
                assert_eq!(
                    *app.world().get::<Visibility>(*entity).unwrap(),
                    if mode == Mode::Canvas {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    }
                );
            }
        }
    }

    #[test]
    fn clock_follows_mission_without_an_empty_row_at_every_size() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let clock = clock_position(size);
            let scale = ui_scale(size);
            assert_eq!(clock.x, -size.x * 0.5 + 24.0 * scale);
            assert_eq!(coordinate_position(size, 51.0).y - clock.y, 22.0 * scale);
        }
    }

    #[test]
    fn footer_rows_share_a_scaled_column_and_half_sits_beside_charging() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let scale = ui_scale(size);
            let hold = hold_position(size);
            let cycle = cycle_position(size);
            let half_distance = minus_half_position(size);
            let controls = controls_position(size);
            let sound = sound_position(size);
            assert_eq!(hold.x, cycle.x);
            assert_eq!(half_distance, footer_position(size, 208.0, 28.0));
            assert!(half_distance.x + 44.0 * scale < cycle.x - 4.0 * scale);
            assert_eq!(hold.x, controls.x);
            assert_eq!(controls.x, sound.x);
            let step = if size.y < 360.0 { 16.0 } else { 20.0 } * scale;
            assert_eq!(cycle.y - hold.y, step);
            assert_eq!(hold.y - sound.y, step);
            assert_eq!(sound.y - controls.y, step);
            let nested = cycle_start_position(size, true);
            assert_eq!(cycle_start_position(size, false), cycle);
            assert_eq!(nested.x, cycle.x);
            assert_eq!(nested.y - cycle.y, step);
            assert!(nested.y + 8.0 * scale <= -size.y * 0.5 + footer_height(size));
            assert!(controls.y - 8.0 * scale >= -size.y * 0.5);
            assert!(sound.x + 152.0 * scale <= size.x * 0.5 - 12.0 * scale);
        }
    }

    #[test]
    fn large_windows_enlarge_controls() {
        assert_eq!(ui_scale(Vec2::new(960.0, 640.0)), 1.0);
        assert!((ui_scale(Vec2::new(1920.0, 1080.0)) - 1.1375).abs() < 0.0001);
        assert_eq!(ui_scale(Vec2::new(2560.0, 1440.0)), 1.25);
        assert_eq!(ui_scale(Vec2::new(3840.0, 2160.0)), 1.25);
        assert_eq!(ui_scale(Vec2::new(440.0, 1440.0)), 1.0);
        assert!(compact_footer(Vec2::new(759.0, 640.0)));
        assert!(!compact_footer(Vec2::new(760.0, 640.0)));
    }

    #[test]
    fn signed_coordinate_fields_keep_separators_and_units_aligned() {
        let target = [-17, -19];
        for (cell, expected) in [
            ([0, 0], "  0:  0"),
            ([22, 4], " 22:  4"),
            ([99, 99], " 99: 99"),
            ([-9, -9], " -9: -9"),
            ([-99, -99], "-99:-99"),
        ] {
            let current = aligned_coordinates(cell, cell, target);
            let mission = aligned_coordinates(target, cell, target);
            assert_eq!(current, expected);
            assert_eq!(mission, "-17:-19");
            assert_eq!(current.find(':'), Some(3));
            assert_eq!(current.len(), mission.len());
        }
    }

    #[test]
    fn larger_coordinates_expand_both_rows_without_truncating_signed_values() {
        for (current, target) in [([-1234, 5], [0, -6789]), ([i64::MIN, i64::MAX], [0, 0])] {
            let a = aligned_coordinates(current, current, target);
            let b = aligned_coordinates(target, current, target);
            assert_eq!(a.find(':'), b.find(':'));
            assert_eq!(a.len(), b.len());
            for (text, cell) in [(a, current), (b, target)] {
                let (x, y) = text.split_once(':').unwrap();
                assert_eq!(x.trim().parse::<i64>().unwrap(), cell[0]);
                assert_eq!(y.trim().parse::<i64>().unwrap(), cell[1]);
            }
        }
    }

    #[test]
    fn current_and_mission_coordinates_share_a_fixed_column_when_resized() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1920.0, 1080.0),
        ] {
            let current = current_coordinate_position(size, Mode::Journey);
            let mission = coordinate_position(size, 51.0);
            assert_eq!(current.x, mission.x);
            assert!((current.x + size.x * 0.5 - 108.0 * ui_scale(size)).abs() < 0.001);
            assert!((current.y - mission.y - 22.0 * ui_scale(size)).abs() < 0.001);
        }
    }

    #[test]
    fn camera_frame_keeps_vimmy_clear_of_mission_hud_and_controls() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1920.0, 1080.0),
        ] {
            let (frame, bias) = movement_frame(size);
            let half = frame * 0.25;
            assert!(bias.y + half.y + 70.0 <= size.y * 0.5 - header_height(size));
            assert!(bias.y - half.y - 4.0 >= -size.y * 0.5 + footer_height(size));
        }
    }

    #[test]
    fn adaptive_panels_keep_the_character_and_guidance_clear_across_viewports() {
        for width in (440..=3840).step_by(40) {
            for height in (320..=2160).step_by(40) {
                let size = Vec2::new(width as f32, height as f32);
                let (frame, bias) = movement_frame(size);
                let half = frame * 0.25;
                assert!(bias.y + half.y + 70.0 <= size.y * 0.5 - header_height(size));
                assert!(bias.y - half.y - 4.0 >= -size.y * 0.5 + footer_height(size));
                for target in [Vec2::new(10000.0, 10000.0), Vec2::new(-10000.0, -10000.0)] {
                    let (point, _) = guide(target, size).unwrap();
                    assert!(point.y < size.y * 0.5 - header_height(size));
                    assert!(point.y > -size.y * 0.5 + footer_height(size));
                }
            }
        }
    }

    #[test]
    fn offscreen_guidance_stays_outside_the_minimap_at_every_size() {
        for size in [
            Vec2::new(560.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            for setting in -1..=3 {
                let map = minimap::panel(size, setting, Mode::Journey).unwrap();
                for target in [
                    Vec2::new(10000.0, 10000.0),
                    Vec2::new(10000.0, -10000.0),
                    Vec2::new(-10000.0, 0.0),
                ] {
                    let (point, angle) = guide_reserved(target, size, Some(map)).unwrap();
                    assert!(point.is_finite() && angle.is_finite());
                    assert!(point.x + 14.0 < map.min.x);
                }
            }
        }
    }

    #[test]
    fn offscreen_guidance_is_finite_and_inside_safe_edges() {
        for size in [Vec2::new(440.0, 320.0), Vec2::new(960.0, 640.0)] {
            assert!(guide(Vec2::ZERO, size).is_none());
            for target in [
                Vec2::new(10000.0, 1.0),
                Vec2::new(-10000.0, 8000.0),
                Vec2::new(0.0, -10000.0),
            ] {
                let (point, angle) = guide(target, size).unwrap();
                assert!(point.is_finite() && angle.is_finite());
                assert!(point.x.abs() <= size.x * 0.5 - 35.0);
                assert!(point.y < size.y * 0.5 - header_height(size));
                assert!(point.y > -size.y * 0.5 + footer_height(size));
            }
        }
    }
}
