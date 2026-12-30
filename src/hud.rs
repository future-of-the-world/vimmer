//! Compact paper backgrounds follow individual HUD rows, not the widest panel row.

#[path = "hud_smoke.rs"]
pub mod smoke;

use crate::{
    CHARGING_ROW_PADDING, DIRECTION_ARROW_OFFSET, Preferences, SceneNode, art, charging_row_min,
    counter_box_size, counter_position,
    game::{Game, Mode},
    key_position,
    motion::{Direction, Motion},
    scene::{self, WorldNode},
};
use bevy::{prelude::*, sprite::Anchor, text::TextLayoutInfo, window::PrimaryWindow};

const PAPER: Color = Color::srgb_u8(0xE6, 0xE8, 0xE1);
pub const KEYCAP: Color = Color::srgb_u8(0xF5, 0xF6, 0xF1);
const PADDING: Vec2 = Vec2::new(4.0, 2.0);
const BACKGROUND_Z: f32 = 90.0;

const INK_DOT_RADIUS: f32 = 2.5;
const INK_INDICATOR_RADIUS: f32 = 10.0;

#[derive(Component)]
pub(crate) struct CounterInkIndicator;

#[derive(Component)]
struct CounterInkDot;

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (paint, apply_visibility)
            .chain()
            .after(bevy::sprite::update_text2d_layout)
            // Publish resized meshes before extraction, in the same frame as
            // their new centers. Otherwise old geometry briefly shifts left/right.
            .before(bevy::asset::AssetEventSystems)
            .before(bevy::transform::TransformSystems::Propagate),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Group {
    Coordinates,
    Mission,
    Clock,
    Mode,
    Counter,
    Charging,
    Directions,
    Hold,
    Cycle,
    EndCycle,
    Controls,
    Sound,
    HubReturn,
    ClearInk,
    Pen,
    Link,
    Zoom,
    Pan,
    Follow,
    Export,
    Text,
}

impl Group {
    const ALL: [Self; 21] = [
        Self::Coordinates,
        Self::Mission,
        Self::Clock,
        Self::Mode,
        Self::Counter,
        Self::Charging,
        Self::Directions,
        Self::Hold,
        Self::Cycle,
        Self::EndCycle,
        Self::Controls,
        Self::Sound,
        Self::HubReturn,
        Self::ClearInk,
        Self::Pen,
        Self::Link,
        Self::Zoom,
        Self::Pan,
        Self::Follow,
        Self::Export,
        Self::Text,
    ];

    fn read_only_header(self) -> bool {
        matches!(
            self,
            Self::Coordinates | Self::Mission | Self::Clock | Self::Mode
        )
    }

    fn available(self, motion: &Motion, mode: Mode) -> bool {
        match self {
            Self::HubReturn => mode.holds_to_hub(),
            Self::ClearInk | Self::Pen | Self::Link | Self::Zoom | Self::Pan | Self::Follow => {
                mode == Mode::Canvas
            }
            Self::Export | Self::Text => scene::FooterLayout::HAS_EXPORT && mode == Mode::Canvas,
            Self::Cycle => motion.recording(),
            Self::EndCycle => motion.recording() && motion.has_nested_cycle(),
            _ => true,
        }
    }

    fn available_in(
        self,
        motion: &Motion,
        game: Option<&Game>,
        mobile: bool,
        buffer: Option<&crate::buffer::TextBuffer>,
    ) -> bool {
        if self == Self::Cycle && !motion.recording() {
            return !mobile
                && game.is_some_and(|game| game.mode == Mode::Canvas)
                && buffer.is_some_and(|buffer| buffer.playing(motion) || buffer.finishing());
        }
        if matches!(self, Self::Zoom | Self::Pan | Self::Follow) && mobile {
            return false;
        }
        if self == Self::HubReturn {
            return game.is_some_and(Game::can_return_to_hub);
        }
        self.available(motion, game.map_or(Mode::Hub, |game| game.mode))
    }

    /// Maximum safe row bounds; the painted background hugs actual content.
    fn slot(
        self,
        size: Vec2,
        mode: Mode,
        footer: &scene::FooterLayout,
        canvas_navigation: bool,
    ) -> Rect {
        let scale = scene::ui_scale(size);
        let width = size.x / scale;
        let (a, b) = match self {
            Self::Coordinates | Self::Mission | Self::Clock => {
                let row = match self {
                    Self::Coordinates => scene::HEADER_TOP_ROW,
                    Self::Mission => 51.0,
                    _ => 73.0,
                };
                let mut right =
                    scene::header_position(size, (width - 152.0).min(480.0), row - 11.0);
                if self == Self::Coordinates
                    && canvas_navigation
                    && scene::NavigationHint::on_top_row(size)
                {
                    right.x = right
                        .x
                        .min(scene::NavigationHint::Zoom.slot(size).min.x - 8.0 * scale);
                }
                (scene::header_position(size, 20.0, row + 11.0), right)
            }
            Self::Mode => (
                scene::header_position(size, width - 136.0, scene::HEADER_TOP_ROW + 11.0),
                scene::header_position(size, width - 20.0, scene::HEADER_TOP_ROW - 11.0),
            ),
            Self::Zoom => return scene::NavigationHint::Zoom.slot(size),
            Self::Pan => return scene::NavigationHint::Pan.slot(size),
            Self::Follow => return scene::NavigationHint::Follow.slot(size),
            Self::Counter => return counter_slot(size),
            Self::Charging => (
                charging_row_min(size),
                scene::minus_half_position(size) + Vec2::new(40.0, CHARGING_ROW_PADDING) * scale,
            ),
            Self::Directions => return directions_slot(size),
            Self::Hold
            | Self::Cycle
            | Self::EndCycle
            | Self::Controls
            | Self::Sound
            | Self::HubReturn
            | Self::ClearInk
            | Self::Pen
            | Self::Link
            | Self::Export
            | Self::Text => {
                let point = match self {
                    Self::Pen => footer.pen(),
                    Self::Link => footer.link(),
                    Self::Export => footer.export(),
                    Self::Text => footer.text(),
                    Self::ClearInk => footer.clear(),
                    Self::Hold => footer.row(2),
                    Self::Cycle => footer.row(4),
                    Self::EndCycle => footer.row(3),
                    Self::Controls => footer.row(0),
                    Self::Sound => footer.row(1),
                    Self::HubReturn => footer.row(-1),
                    _ => unreachable!(),
                };
                let half_height = if mode == Mode::Canvas {
                    (footer.row(0).y - footer.row(-1).y) * 0.5 / scale - 0.1
                } else {
                    10.0 * footer.text_scale
                };
                (
                    point - Vec2::new(4.0, half_height) * scale,
                    point + Vec2::new(156.0, half_height) * scale,
                )
            }
        };
        Rect::from_corners(a, b)
    }

    fn geometry(self, size: Vec2) -> Option<Rect> {
        let scale = scene::ui_scale(size);
        match self {
            Self::Counter => Some(counter_slot(size)),
            Self::Charging => Some(Rect::from_corners(
                charging_row_min(size),
                scene::minus_half_position(size) + Vec2::splat(CHARGING_ROW_PADDING) * scale,
            )),
            Self::Directions => Some(directions_slot(size)),
            _ => None,
        }
    }
}

#[derive(Component)]
pub(crate) struct Island {
    group: Group,
    size: Vec2,
    rectangle: Option<Rect>,
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    let paper = materials.add(PAPER);
    commands
        .spawn((
            CounterInkIndicator,
            Mesh2d(meshes.add(Circle::new(INK_INDICATOR_RADIUS))),
            MeshMaterial2d(paper.clone()),
            Transform::default(),
            Visibility::Hidden,
        ))
        .with_child((
            CounterInkDot,
            Mesh2d(meshes.add(Circle::new(INK_DOT_RADIUS))),
            MeshMaterial2d(materials.add(art::BODY_INK)),
            Transform::from_xyz(0.0, 0.0, 1.0),
            Visibility::Inherited,
        ));
    for group in Group::ALL {
        if matches!(group, Group::Export | Group::Text) && !scene::FooterLayout::HAS_EXPORT {
            continue;
        }
        commands.spawn((
            Island {
                group,
                size: Vec2::ZERO,
                rectangle: None,
            },
            Mesh2d(meshes.add(art::rounded_panel_mesh(Vec2::ONE, 0.5))),
            MeshMaterial2d(paper.clone()),
            Transform::default(),
        ));
    }
}

pub(crate) fn directions_slot(size: Vec2) -> Rect {
    const RIGHT_PADDING: f32 = 6.0;
    let scale = scene::ui_scale(size);
    Rect::from_corners(
        key_position(Direction::Left, size) - Vec2::splat(17.0) * scale,
        key_position(Direction::Right, size)
            + Vec2::new(DIRECTION_ARROW_OFFSET + 4.5 + RIGHT_PADDING, 17.0) * scale,
    )
}

// Fixed three-digit width for 1..=999.
fn counter_slot(size: Vec2) -> Rect {
    let half = counter_box_size() * scene::ui_scale(size) * 0.5;
    let center = counter_position(size);
    Rect::from_corners(center - half, center + half)
}

fn glyph_top_offset(layout: &TextLayoutInfo) -> Option<f32> {
    if !layout.scale_factor.is_finite() || layout.scale_factor <= 0.0 {
        return None;
    }
    // Bevy positions glyphs by their centers in physical pixels, with y down
    // from the top of the text box. Use their rendered bounds, not line height.
    layout
        .glyphs
        .iter()
        .map(|glyph| glyph.position.y - glyph.atlas_info.rect.height() * 0.5)
        .reduce(f32::min)
        .map(|top| top / layout.scale_factor)
}

// Parley shapes an empty string as a fake space so a cursor can be sized. Native
// builds resolve that space to a system font, so an empty label reports a
// non-zero size without any glyph. Only labels with content earn paper.
fn has_content(text: &Text2d) -> bool {
    !text.0.trim().is_empty()
}

fn text_group(node: Option<&SceneNode>, world: Option<&WorldNode>) -> Option<Group> {
    match (node, world) {
        (Some(SceneNode::Coordinates), _) => Some(Group::Coordinates),
        (_, Some(WorldNode::MissionLabel | WorldNode::MissionCoordinates)) => Some(Group::Mission),
        (_, Some(WorldNode::Clock)) => Some(Group::Clock),
        (_, Some(WorldNode::ModeLabel)) => Some(Group::Mode),
        (Some(SceneNode::Counter), _) => Some(Group::Counter),
        (Some(SceneNode::SpeedKeyLabel(_) | SceneNode::SpeedAmount(_)), _) => Some(Group::Charging),
        (Some(SceneNode::KeyLabel(_)), _) => Some(Group::Directions),
        (Some(SceneNode::HoldLabel), _) => Some(Group::Hold),
        (Some(SceneNode::CycleLabel), _) => Some(Group::Cycle),
        (Some(SceneNode::EndCycleLabel), _) => Some(Group::EndCycle),
        (Some(SceneNode::MinusHalfKeyLabel | SceneNode::MinusHalfLabel), _) => {
            Some(Group::Charging)
        }
        (Some(SceneNode::ControlsLabel), _) => Some(Group::Controls),
        (Some(SceneNode::HubReturnLabel), _) => Some(Group::HubReturn),
        (Some(SceneNode::ClearInkLabel), _) => Some(Group::ClearInk),
        (Some(SceneNode::PenLabel), _) => Some(Group::Pen),
        (Some(SceneNode::LinkLabel), _) => Some(Group::Link),
        (Some(SceneNode::ZoomLabel), _) => Some(Group::Zoom),
        (Some(SceneNode::PanLabel), _) => Some(Group::Pan),
        (Some(SceneNode::FollowLabel), _) => Some(Group::Follow),
        #[cfg(any(test, target_arch = "wasm32"))]
        (Some(SceneNode::ExportLabel), _) => Some(Group::Export),
        #[cfg(any(test, target_arch = "wasm32"))]
        (Some(SceneNode::TextLabel), _) => Some(Group::Text),
        (Some(SceneNode::SoundLabel), _) => Some(Group::Sound),
        _ => None,
    }
}

fn is_control(node: Option<&SceneNode>, world: Option<&WorldNode>) -> bool {
    node.is_some_and(|node| !matches!(node, SceneNode::Body | SceneNode::Face | SceneNode::Eye))
        || matches!(
            world,
            Some(
                WorldNode::MissionLabel
                    | WorldNode::MissionCoordinates
                    | WorldNode::Clock
                    | WorldNode::ModeLabel
            )
        )
}

fn startup_prompt_visible() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        crate::web_start::waiting_for_audio()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

// Apply one visibility rule to glyphs, keycaps, arrows and paper together. World
// scenery/markers and minimap entities are deliberately not control entities.
#[allow(clippy::type_complexity)]
pub fn apply_visibility(
    buffer: Option<Res<crate::buffer::TextBuffer>>,
    prefs: Res<Preferences>,
    game: Option<Res<Game>>,
    map: Option<Res<crate::map_view::MapState>>,
    motion: Res<Motion>,
    mut nodes: Query<(
        Option<&SceneNode>,
        Option<&WorldNode>,
        Option<&Island>,
        &mut Visibility,
        Option<&mut Transform>,
    )>,
) {
    let header_only = map.as_ref().is_some_and(|m| m.active) || startup_prompt_visible();
    let zoom = map
        .as_deref()
        .map_or(1.0, crate::map_view::MapState::canvas_scale);
    let camera =
        crate::map_view::display_pose(map.as_deref(), motion.pose(prefs.motion.reduced())).camera;
    for (node, world, island, mut visibility, transform) in &mut nodes {
        if !is_control(node, world) && island.is_none() {
            continue;
        }
        let group = island
            .map(|island| island.group)
            .or_else(|| text_group(node, world));
        let next = if (header_only && !group.is_some_and(Group::read_only_header))
            || prefs.controls_hidden
            || group.is_some_and(|group| {
                !group.available_in(
                    &motion,
                    game.as_deref(),
                    prefs.mobile_viewer,
                    buffer.as_deref(),
                )
            }) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        // Layout uses screen pixels. Offset the orthographic zoom only after
        // text fitting and island measurement, before transform propagation.
        if zoom != 1.0
            && next != Visibility::Hidden
            && let Some(mut transform) = transform
        {
            let offset = transform.translation.truncate() - camera;
            transform.translation = (camera + offset * zoom).extend(transform.translation.z);
            transform.scale *= zoom;
        }
        if *visibility != next {
            *visibility = next;
        }
    }
}

fn is_coordinate(node: Option<&SceneNode>, world: Option<&WorldNode>) -> bool {
    matches!(node, Some(SceneNode::Coordinates))
        || matches!(world, Some(WorldNode::MissionCoordinates))
}

fn fitting_scale(rectangle: Rect, position: Vec2, anchor: &Anchor, width: f32) -> f32 {
    if width <= 0.0 {
        return 1.0;
    }
    let left = 0.5 + anchor.as_vec().x;
    let right = 0.5 - anchor.as_vec().x;
    let left_fit = if left > 0.0 {
        (position.x - rectangle.min.x) / (width * left)
    } else {
        1.0
    };
    let right_fit = if right > 0.0 {
        (rectangle.max.x - position.x) / (width * right)
    } else {
        1.0
    };
    left_fit.min(right_fit).clamp(0.0, 1.0)
}

fn text_rectangle(position: Vec2, anchor: &Anchor, size: Vec2) -> Rect {
    let top_left = position + (Anchor::TOP_LEFT.as_vec() - anchor.as_vec()) * size;
    Rect::from_corners(top_left - Vec2::Y * size.y, top_left + Vec2::X * size.x)
}

fn include(bounds: &mut Option<Rect>, rectangle: Rect) {
    *bounds = Some(bounds.map_or(rectangle, |r| {
        Rect::from_corners(r.min.min(rectangle.min), r.max.max(rectangle.max))
    }));
}

// Current-frame text layout runs first; transform propagation and visibility run
// afterward. Mesh asset events must also run afterward, so the GPU receives the
// same-frame geometry rather than drawing yesterday's mesh at today's center.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn paint(
    buffer: Option<Res<crate::buffer::TextBuffer>>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    game: Option<Res<Game>>,
    map: Option<Res<crate::map_view::MapState>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut islands: Query<(&mut Island, &Mesh2d, &mut Transform), Without<Text2d>>,
    mut ink_indicator: Query<
        (&mut Transform, &mut Visibility),
        (With<CounterInkIndicator>, Without<Island>, Without<Text2d>),
    >,
    mut ink_dot: Query<&mut Visibility, (With<CounterInkDot>, Without<CounterInkIndicator>)>,
    mut texts: Query<(
        Option<&SceneNode>,
        Option<&WorldNode>,
        &TextLayoutInfo,
        &Anchor,
        &Text2d,
        &mut Transform,
    )>,
) {
    let _span = crate::profile::span(crate::profile::Stage::Hud);
    let size = Vec2::new(window.width(), window.height());
    let scale = scene::ui_scale(size);
    let mode = game.as_ref().map_or(Mode::Hub, |game| game.mode);
    let footer_layout = scene::FooterLayout::for_game(size, game.as_deref());
    let camera =
        crate::map_view::display_pose(map.as_deref(), motion.pose(prefs.motion.reduced())).camera;
    let padding = PADDING * scale;
    let fullmap = map.as_ref().is_some_and(|m| m.active);
    let canvas_navigation = mode == Mode::Canvas && !fullmap && !prefs.mobile_viewer;
    let coordinate_fit = texts
        .iter()
        .filter(|(node, world, _, _, text, _)| is_coordinate(*node, *world) && has_content(text))
        .map(|(node, world, layout, anchor, _, transform)| {
            let slot = text_group(node, world).unwrap().slot(
                size,
                mode,
                &footer_layout,
                canvas_navigation,
            );
            fitting_scale(
                Rect::from_corners(slot.min + padding, slot.max - padding),
                transform.translation.truncate() - camera,
                anchor,
                layout.size.x * scale,
            )
        })
        .fold(1.0_f32, f32::min);
    let mut bounds = Group::ALL.map(|group| {
        (!prefs.controls_hidden && (!fullmap || group.read_only_header()))
            .then(|| group.geometry(size))
            .flatten()
    });
    let mut counter_glyph_top = None;
    for (node, world, layout, anchor, text, mut transform) in &mut texts {
        let Some(group) = text_group(node, world) else {
            continue;
        };
        if group.read_only_header() {
            transform.translation.z = if fullmap { 123.0 } else { 101.0 };
        }
        if prefs.controls_hidden
            || !group.available_in(
                &motion,
                game.as_deref(),
                prefs.mobile_viewer,
                buffer.as_deref(),
            )
            || (fullmap && !group.read_only_header())
        {
            continue; // No text bounds means no paper island either.
        }
        let slot = group.slot(size, mode, &footer_layout, canvas_navigation);
        let position = transform.translation.truncate() - camera;
        let in_footer = matches!(
            group,
            Group::Cycle
                | Group::EndCycle
                | Group::Hold
                | Group::Controls
                | Group::Sound
                | Group::HubReturn
                | Group::ClearInk
                | Group::Pen
                | Group::Link
                | Group::Export
                | Group::Text
        );
        let padding = if in_footer && mode == Mode::Canvas {
            Vec2::new(PADDING.x, 1.0) * scale
        } else {
            padding
        };
        let end_padding = if matches!(node, Some(SceneNode::MinusHalfLabel)) {
            Vec2::new(padding.x * 2.0, padding.y)
        } else {
            padding
        };
        let base_scale = scale
            * if in_footer {
                footer_layout.text_scale
            } else {
                1.0
            };
        let fit = if is_coordinate(node, world) {
            coordinate_fit
        } else {
            fitting_scale(
                Rect::from_corners(slot.min + padding, slot.max - end_padding),
                position,
                anchor,
                layout.size.x * base_scale,
            )
        };
        let text_scale = base_scale * fit;
        transform.scale = Vec3::splat(text_scale);
        if has_content(text) && layout.size.cmpgt(Vec2::ZERO).all() {
            let text = text_rectangle(position, anchor, layout.size * text_scale);
            if group == Group::Counter {
                counter_glyph_top = glyph_top_offset(layout).map(|y| text.max.y - y * text_scale);
            }
            include(
                &mut bounds[group as usize],
                Rect::from_corners(text.min - padding, text.max + end_padding),
            );
        }
    }
    let indicator_position =
        bounds[Group::Counter as usize]
            .zip(counter_glyph_top)
            .map(|(card, glyph_top)| {
                let gap = card.max.y - glyph_top;
                // Mirror the digit gap to the outer circle, not the inset dot.
                let center = card.max.y + gap + INK_INDICATOR_RADIUS * scale;
                Vec2::new(counter_position(size).x, center)
            });
    let show_indicator = indicator_position.is_some() && !startup_prompt_visible();
    for (mut transform, mut visibility) in &mut ink_indicator {
        if let Some(position) = indicator_position {
            let zoom = map
                .as_deref()
                .map_or(1.0, crate::map_view::MapState::canvas_scale);
            transform.translation = (camera + position * zoom).extend(BACKGROUND_Z);
            transform.scale = Vec3::splat(scale * zoom);
        }
        visibility.set_if_neq(if show_indicator {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    for mut visibility in &mut ink_dot {
        visibility.set_if_neq(if motion.counter_draws_ink() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    for (mut island, mesh, mut transform) in &mut islands {
        let z = if fullmap && island.group.read_only_header() {
            122.0
        } else {
            BACKGROUND_Z
        };
        transform.translation.z = z;
        island.rectangle = bounds[island.group as usize];
        let Some(rectangle) = island.rectangle else {
            transform.scale = Vec3::ZERO;
            continue;
        };
        let design_size = rectangle.size() / scale;
        if (island.size - design_size).abs().max_element() > 0.01 {
            *meshes
                .get_mut(&mesh.0)
                .expect("island mesh remains allocated") =
                art::rounded_panel_mesh(design_size, 5.0);
            island.size = design_size;
        }
        transform.translation = (camera + rectangle.center()).extend(z);
        transform.scale = Vec3::splat(scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{motion::MAX_COUNTER, speed_key_position};

    const SIZES: [Vec2; 8] = [
        Vec2::new(440.0, 320.0),
        Vec2::new(440.0, 1440.0),
        Vec2::new(759.0, 640.0),
        Vec2::new(760.0, 640.0),
        Vec2::new(960.0, 640.0),
        Vec2::new(960.0, 1080.0),
        Vec2::new(1920.0, 1080.0),
        Vec2::new(2560.0, 1440.0),
    ];

    #[test]
    fn row_slots_stay_separate_inside_the_header_and_footer() {
        assert_eq!(PAPER.alpha(), 1.0);
        assert_ne!(PAPER, KEYCAP);
        let strip_edges = [623.0, 624.0].map(|width| Vec2::new(width, 640.0));
        for (size, (mode, can_return_to_hub)) in
            SIZES.into_iter().chain(strip_edges).flat_map(|size| {
                [
                    (Mode::Hub, false),
                    (Mode::Level(0), true),
                    (Mode::Canvas, true),
                    (Mode::Canvas, false),
                ]
                .map(|mode| (size, mode))
            })
        {
            let footer = scene::FooterLayout::new(size, mode, can_return_to_hub);
            let slots: Vec<_> = Group::ALL
                .into_iter()
                .filter(|group| {
                    !(mode == Mode::Canvas && *group == Group::Mission)
                        && (!matches!(group, Group::HubReturn) || can_return_to_hub)
                        && (!matches!(
                            group,
                            Group::ClearInk
                                | Group::Pen
                                | Group::Link
                                | Group::Zoom
                                | Group::Pan
                                | Group::Follow
                                | Group::Export
                                | Group::Text
                        ) || mode == Mode::Canvas)
                })
                .map(|group| (group, group.slot(size, mode, &footer, mode == Mode::Canvas)))
                .collect();
            for (index, (group, slot)) in slots.iter().enumerate() {
                assert!(slot.min.cmpgt(-size * 0.5).all());
                assert!(slot.max.cmplt(size * 0.5).all());
                if group.read_only_header()
                    || matches!(group, Group::Zoom | Group::Pan | Group::Follow)
                {
                    assert!(slot.min.y >= size.y * 0.5 - scene::header_height(size));
                } else {
                    let mut top = -size.y * 0.5 + scene::footer_height(size);
                    if mode == Mode::Canvas {
                        top = top.max(footer.menu_top());
                    }
                    assert!(slot.max.y <= top);
                }
                for (_, other) in &slots[index + 1..] {
                    let overlap = slot.intersect(*other).size();
                    assert!(
                        overlap.x <= 0.001 || overlap.y <= 0.001,
                        "{size:?}: {slot:?} / {other:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn half_control_shares_the_charging_row_without_an_extra_island() {
        let mut motion = Motion::default();
        let count = |motion: &Motion| {
            Group::ALL
                .into_iter()
                .filter(|group| group.available(motion, Mode::Hub))
                .count()
        };
        for node in [
            SceneNode::SpeedKeyLabel(0),
            SceneNode::SpeedAmount(2),
            SceneNode::MinusHalfKeyLabel,
            SceneNode::MinusHalfLabel,
        ] {
            assert_eq!(text_group(Some(&node), None), Some(Group::Charging));
        }
        assert_eq!(count(&motion), 10);
        motion.hold_input(true, true);
        motion.tick(0.0, &[], [false; 4], true, true, Vec2::new(960.0, 640.0));
        assert_eq!(count(&motion), 11);
        motion.cycle_input(true, false, Vec::new());
        motion.tick(0.0, &[], [false; 4], true, true, Vec2::new(960.0, 640.0));
        assert_eq!(count(&motion), 12);
        motion.interrupt();
        assert_eq!(count(&motion), 10);
        assert!(Group::Charging.available(&motion, Mode::Hub));
    }

    #[test]
    fn counter_has_a_small_fixed_three_digit_row_above_the_charging_row() {
        for size in SIZES {
            let scale = scene::ui_scale(size);
            let counter = Group::Counter.geometry(size).unwrap();
            let charging = Group::Charging.geometry(size).unwrap();
            assert!(
                (counter.size() / scale - counter_box_size())
                    .abs()
                    .max_element()
                    < 0.001
            );
            assert!(counter.size().x / scale < 34.0);
            assert!((counter.min.x - charging.min.x).abs() < 0.001);
            assert!(counter.max.x < charging.max.x);
            assert!(counter.min.y > charging.max.y);
            let bounding_size = counter.max.max(charging.max) - counter.min.min(charging.min);
            assert!(
                counter.size().x * counter.size().y + charging.size().x * charging.size().y
                    < bounding_size.x * bounding_size.y * 0.7
            );
        }
        assert_eq!(MAX_COUNTER, 999);
    }

    #[test]
    fn footer_panels_share_a_center_line_when_side_by_side() {
        for size in SIZES {
            let charging = Group::Charging.geometry(size).unwrap();
            let directions = Group::Directions.geometry(size).unwrap();
            if scene::compact_footer(size) {
                assert!(directions.min.y > charging.max.y, "{size:?}");
            } else {
                assert!(directions.min.x > charging.max.x, "{size:?}");
                assert!(
                    (directions.center().y - charging.center().y).abs() < 0.001,
                    "{size:?}"
                );
            }
        }
    }

    #[test]
    fn geometry_backings_cover_keycaps_arrows_and_unchanged_click_targets() {
        for size in SIZES {
            let scale = scene::ui_scale(size);
            let directions = Group::Directions.geometry(size).unwrap();
            let left_key_edge = key_position(Direction::Left, size).x - 16.0 * scale;
            let right_arrow_edge =
                key_position(Direction::Right, size).x + (DIRECTION_ARROW_OFFSET + 4.5) * scale;
            assert!((left_key_edge - directions.min.x - scale).abs() < 0.001);
            assert!((directions.max.x - right_arrow_edge - 6.0 * scale).abs() < 0.001);
            for direction in Direction::ALL {
                let key = key_position(direction, size);
                assert!(directions.contains(key - Vec2::splat(16.0 * scale)));
                assert!(directions.contains(key + Vec2::splat(16.0 * scale)));
                let arrow = key + Vec2::X * DIRECTION_ARROW_OFFSET * scale;
                assert!(directions.contains(arrow - Vec2::splat(4.5 * scale)));
                assert!(directions.contains(arrow + Vec2::splat(4.5 * scale)));
            }
            let charging = Group::Charging.geometry(size).unwrap();
            let half_key = scene::minus_half_position(size);
            assert!(charging.contains(half_key - Vec2::splat(12.0 * scale)));
            assert!(charging.contains(half_key + Vec2::splat(12.0 * scale)));
            // The formerly separate backgrounds are now one continuous row.
            assert!(charging.contains((speed_key_position(2, size) + half_key) * 0.5));
            let centers = [
                speed_key_position(0, size),
                speed_key_position(1, size),
                speed_key_position(2, size),
                half_key,
            ];
            for (pair, amount_width) in centers.windows(2).zip([6.0, 18.0, 6.0]) {
                let amount_end = pair[0].x + (crate::SPEED_AMOUNT_OFFSET + amount_width) * scale;
                let next_key_edge = pair[1].x - 12.0 * scale;
                assert!((next_key_edge - amount_end - 20.0 * scale).abs() < 0.001);
                assert_eq!(pair[0].y, pair[1].y);
            }
            for index in 0..3 {
                let key = speed_key_position(index, size);
                assert!(charging.contains(key - Vec2::splat(12.0 * scale)));
                assert!(charging.contains(key + Vec2::splat(12.0 * scale)));
            }
        }
    }

    #[test]
    fn measured_rows_hug_their_own_content_and_keep_coordinate_columns_aligned() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .init_resource::<Motion>()
            .insert_resource(Preferences {
                motion: crate::motion::MotionMode::Reduced,
                ..default()
            })
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            )
            .add_systems(Update, (paint, apply_visibility).chain());
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let current = app
            .world_mut()
            .spawn((
                SceneNode::Coordinates,
                Text2d::new("current"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(400.0, 16.8),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let target = app
            .world_mut()
            .spawn((
                WorldNode::MissionCoordinates,
                Text2d::new("target and distance"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(800.0, 16.8),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let counter = app
            .world_mut()
            .spawn((
                SceneNode::Counter,
                Text2d::new("1"),
                Anchor::CENTER,
                TextLayoutInfo {
                    size: Vec2::new(7.2, 14.4),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let cycle_hint = app
            .world_mut()
            .spawn((
                SceneNode::CycleLabel,
                Text2d::new("counter/; + g / nest"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(108.0, 14.4),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let end_hint = app
            .world_mut()
            .spawn((
                SceneNode::EndCycleLabel,
                Text2d::new("cycle depth / 2"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(93.6, 14.4),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        let half_hint = app
            .world_mut()
            .spawn((
                SceneNode::MinusHalfLabel,
                Text2d::new("half"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(24.0, 12.0),
                    ..default()
                },
                Transform::default(),
            ))
            .id();
        for size in SIZES {
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .resolution
                .set(size.x, size.y);
            app.world_mut()
                .resource_mut::<Motion>()
                .set_camera_bias(Vec2::new(-40.0, 12.0));
            let camera = app.world().resource::<Motion>().pose(true).camera;
            for (entity, row) in [(current, 29.0), (target, 51.0)] {
                *app.world_mut().get_mut::<Transform>(entity).unwrap() =
                    Transform::from_translation(
                        (camera + scene::coordinate_position(size, row)).extend(101.0),
                    );
            }
            *app.world_mut().get_mut::<Transform>(counter).unwrap() =
                Transform::from_translation((camera + counter_position(size)).extend(101.0));
            let cycle_position = (camera + scene::cycle_position(size)).extend(101.0);
            *app.world_mut().get_mut::<Transform>(cycle_hint).unwrap() =
                Transform::from_translation(cycle_position);
            *app.world_mut().get_mut::<Transform>(end_hint).unwrap() =
                Transform::from_translation(cycle_position);
            let half_position = (camera
                + scene::minus_half_position(size)
                + Vec2::X * 16.0 * scene::ui_scale(size))
            .extend(101.0);
            *app.world_mut().get_mut::<Transform>(half_hint).unwrap() =
                Transform::from_translation(half_position);
            app.update();
            assert_eq!(
                app.world().get::<Visibility>(cycle_hint),
                Some(&Visibility::Hidden)
            );
            let current_scale = app.world().get::<Transform>(current).unwrap().scale;
            let target_scale = app.world().get::<Transform>(target).unwrap().scale;
            assert_eq!(current_scale, target_scale);
            let mut query = app.world_mut().query::<(&Island, &Transform)>();
            assert_eq!(query.iter(app.world()).count(), Group::ALL.len());
            let title = query
                .iter(app.world())
                .find(|(i, _)| i.group == Group::Coordinates)
                .unwrap()
                .0
                .rectangle
                .unwrap();
            let mission = query
                .iter(app.world())
                .find(|(i, _)| i.group == Group::Mission)
                .unwrap()
                .0
                .rectangle
                .unwrap();
            assert!(title.size().x < mission.size().x);
            for (island, transform) in query.iter(app.world()) {
                if let Some(rectangle) = island.rectangle {
                    assert_eq!(
                        transform.translation,
                        (camera + rectangle.center()).extend(BACKGROUND_Z)
                    );
                    assert!(
                        (island.size - rectangle.size() / scene::ui_scale(size))
                            .abs()
                            .max_element()
                            < 0.01
                    );
                }
            }
            for (entity, group, anchor) in [
                (current, Group::Coordinates, Anchor::CENTER_LEFT),
                (target, Group::Mission, Anchor::CENTER_LEFT),
                (counter, Group::Counter, Anchor::CENTER),
            ] {
                let t = app.world().get::<Transform>(entity).unwrap();
                let layout = app.world().get::<TextLayoutInfo>(entity).unwrap();
                let text = text_rectangle(
                    t.translation.truncate() - camera,
                    &anchor,
                    layout.size * t.scale.truncate(),
                );
                let row = query
                    .iter(app.world())
                    .find(|(i, _)| i.group == group)
                    .unwrap()
                    .0
                    .rectangle
                    .unwrap();
                assert!(row.contains(text.min) && row.contains(text.max));
            }
            let mesh_count = app.world().resource::<Assets<Mesh>>().len();
            app.update();
            assert_eq!(mesh_count, app.world().resource::<Assets<Mesh>>().len());
            assert_eq!(
                app.world().get::<Transform>(target).unwrap().scale,
                target_scale
            );
            // One or three digits must use precisely the same counter background.
            app.world_mut()
                .get_mut::<TextLayoutInfo>(counter)
                .unwrap()
                .size
                .x = 21.6;
            app.update();
            let mut query = app.world_mut().query::<&Island>();
            assert_eq!(
                query
                    .iter(app.world())
                    .find(|i| i.group == Group::Counter)
                    .unwrap()
                    .rectangle,
                Some(counter_slot(size))
            );
            for (down, pressed, start, end, focused) in [
                (true, true, false, false, true),   // G reveals U.
                (true, false, true, false, true),   // U reveals a separate P row.
                (true, false, true, false, true),   // U nests while P remains visible.
                (true, false, false, true, true),   // P closes only the inner cycle.
                (true, false, false, true, true),   // Last P hides its row and restores start.
                (false, false, false, false, true), // Stopping recording hides both layers.
                (true, true, true, false, true),
                (true, false, false, false, false), // Focus loss hides both too.
            ] {
                {
                    let mut motion = app.world_mut().resource_mut::<Motion>();
                    motion.hold_input(down, pressed);
                    motion.cycle_input(start, end, Vec::new());
                    motion.tick(0.0, &[], [false; 4], focused, true, size);
                }
                app.update();
                let recording = app.world().resource::<Motion>().recording();
                let nested = app.world().resource::<Motion>().cycle_depth() > 0;
                let start_position =
                    (camera + scene::cycle_start_position(size, nested)).extend(101.0);
                *app.world_mut().get_mut::<Transform>(cycle_hint).unwrap() =
                    Transform::from_translation(start_position);
                app.update();
                for (entity, group, position) in [
                    (cycle_hint, Group::Cycle, start_position),
                    (end_hint, Group::EndCycle, cycle_position),
                    (half_hint, Group::Charging, half_position),
                ] {
                    let visible = group == Group::Charging
                        || (recording && (group != Group::EndCycle || nested));
                    assert_eq!(
                        app.world().get::<Visibility>(entity),
                        Some(&if visible {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        })
                    );
                    assert_eq!(
                        app.world().get::<Transform>(entity).unwrap().translation,
                        position
                    );
                    let mut query = app.world_mut().query::<(&Island, &Transform)>();
                    let (island, transform) = query
                        .iter(app.world())
                        .find(|(i, _)| i.group == group)
                        .unwrap();
                    assert_eq!(island.rectangle.is_some(), visible);
                    assert_eq!(transform.scale == Vec3::ZERO, !visible);
                    if let Some(row) = island.rectangle {
                        let scale = scene::ui_scale(size);
                        let height = if group == Group::Charging { 28.0 } else { 20.0 };
                        assert!(row.size().y < height * scale);
                        if group == Group::Charging {
                            let label = app.world().get::<Transform>(entity).unwrap();
                            let layout = app.world().get::<TextLayoutInfo>(entity).unwrap();
                            let text_end =
                                label.translation.x - camera.x + layout.size.x * label.scale.x;
                            assert!((row.max.x - text_end - 2.0 * PADDING.x * scale).abs() < 0.001);
                        }
                    }
                }
            }
        }
        for entity in [current, target] {
            app.world_mut()
                .get_mut::<TextLayoutInfo>(entity)
                .unwrap()
                .size
                .x = 20.0;
        }
        app.update();
        assert_eq!(
            app.world().get::<Transform>(target).unwrap().scale,
            Vec3::splat(scene::ui_scale(SIZES[7]))
        );
    }

    // Bevy lays out an empty Text2d as a fake space. Native builds resolve that
    // space to a system font, so the layout reports a small size with no glyphs.
    #[test]
    fn empty_rows_from_the_real_text_pipeline_leave_no_paper_island() {
        use bevy::{
            asset::AssetId,
            camera::{ComputedCameraValues, RenderTargetInfo, visibility::VisibleEntities},
            sprite::update_text2d_layout,
            text::{
                Font, FontAtlasSet, FontCx, LayoutCx, RemSize, ScaleCx, TextIterScratch,
                TextPipeline, detect_text_needs_rerender,
            },
        };

        fn pipeline(mode: Mode) -> App {
            let mut app = crate::tests::mode_app(mode);
            app.init_resource::<Assets<Font>>()
                .init_resource::<Assets<Image>>()
                .init_resource::<Assets<TextureAtlasLayout>>()
                .init_resource::<FontAtlasSet>()
                .init_resource::<TextPipeline>()
                .init_resource::<FontCx>()
                .init_resource::<LayoutCx>()
                .init_resource::<ScaleCx>()
                .init_resource::<TextIterScratch>()
                .init_resource::<RemSize>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<ColorMaterial>>();
            // Bevy keeps its default font at the default asset id.
            app.world_mut()
                .resource_mut::<Assets<Font>>()
                .insert(
                    AssetId::default(),
                    Font::from_bytes(
                        include_bytes!("../assets/fonts/FiraMono-Regular.ttf").to_vec(),
                    ),
                )
                .unwrap();
            // Text layout only runs for a camera that sees a sprite-class entity.
            let mut visible = VisibleEntities::default();
            visible.push(
                Entity::PLACEHOLDER,
                core::any::TypeId::of::<bevy::sprite::Sprite>(),
            );
            app.world_mut().spawn((
                Camera {
                    computed: ComputedCameraValues {
                        target_info: Some(RenderTargetInfo {
                            physical_size: UVec2::new(1920, 1280),
                            scale_factor: 2.0,
                        }),
                        ..default()
                    },
                    ..default()
                },
                visible,
            ));
            app.add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    scene::spawn(&mut commands, &mut meshes, &mut materials);
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            )
            .add_systems(Update, scene::paint)
            .add_systems(
                PostUpdate,
                (
                    detect_text_needs_rerender,
                    update_text2d_layout,
                    paint,
                    apply_visibility,
                )
                    .chain(),
            );
            for _ in 0..3 {
                app.update();
            }
            app
        }

        let row = |app: &mut App, group: Group| {
            let mut query = app.world_mut().query::<(&Island, &Transform)>();
            let (island, transform) = query
                .iter(app.world())
                .find(|(island, _)| island.group == group)
                .unwrap();
            (island.rectangle, transform.scale)
        };
        let label = |app: &mut App, node: WorldNode| {
            app.world_mut()
                .query_filtered::<(&WorldNode, &TextLayoutInfo), With<Text2d>>()
                .iter(app.world())
                .find(|(world, _)| **world == node)
                .unwrap()
                .1
                .glyphs
                .len()
        };

        for mode in [Mode::Hub, Mode::Canvas] {
            let mut app = pipeline(mode);
            assert_eq!(label(&mut app, WorldNode::Clock), 0, "{mode:?}");
            assert_eq!(label(&mut app, WorldNode::MissionLabel), 0, "{mode:?}");
            for group in [Group::Mission, Group::Clock] {
                assert_eq!(
                    row(&mut app, group),
                    (None, Vec3::ZERO),
                    "{mode:?} {group:?}"
                );
            }
        }
        // The same pipeline still paints rows that carry glyphs.
        let mut app = pipeline(Mode::Journey);
        assert!(label(&mut app, WorldNode::Clock) > 0);
        for group in [Group::Mission, Group::Clock] {
            let (rectangle, scale) = row(&mut app, group);
            assert!(rectangle.is_some(), "{group:?}");
            assert_eq!(scale, Vec3::ONE);
        }
    }

    #[test]
    fn hiding_controls_covers_text_keycaps_arrows_and_islands_but_not_the_world() {
        let mut app = App::new();
        app.init_resource::<Preferences>()
            .init_resource::<Motion>()
            .add_systems(Update, apply_visibility);
        let controls: Vec<_> = [
            SceneNode::Coordinates,
            SceneNode::Counter,
            SceneNode::HoldLabel,
            SceneNode::CycleLabel,
            SceneNode::EndCycleLabel,
            SceneNode::MinusHalfKey,
            SceneNode::MinusHalfKeyLabel,
            SceneNode::MinusHalfLabel,
            SceneNode::ControlsLabel,
            SceneNode::HubReturnLabel,
            SceneNode::ClearInkLabel,
            SceneNode::PenLabel,
            SceneNode::LinkLabel,
            SceneNode::ZoomLabel,
            SceneNode::PanLabel,
            SceneNode::FollowLabel,
            SceneNode::ExportLabel,
            SceneNode::TextLabel,
            SceneNode::SoundLabel,
            SceneNode::SpeedKey(0),
            SceneNode::SpeedKeyLabel(0),
            SceneNode::SpeedAmount(0),
            SceneNode::Key(Direction::Left),
            SceneNode::KeyLabel(Direction::Left),
            SceneNode::Arrow(Direction::Left),
        ]
        .into_iter()
        .map(|node| app.world_mut().spawn((node, Visibility::Inherited)).id())
        .collect();
        let header: Vec<_> = [
            WorldNode::MissionLabel,
            WorldNode::MissionCoordinates,
            WorldNode::Clock,
            WorldNode::ModeLabel,
        ]
        .into_iter()
        .map(|node| app.world_mut().spawn((node, Visibility::Inherited)).id())
        .collect();
        let islands: Vec<_> = Group::ALL
            .into_iter()
            .map(|group| {
                app.world_mut()
                    .spawn((
                        Island {
                            group,
                            size: Vec2::ZERO,
                            rectangle: None,
                        },
                        Visibility::Inherited,
                    ))
                    .id()
            })
            .collect();
        let mut world: Vec<_> = [SceneNode::Body, SceneNode::Face, SceneNode::Eye]
            .into_iter()
            .map(|node| app.world_mut().spawn((node, Visibility::Inherited)).id())
            .collect();
        world.push(
            app.world_mut()
                .spawn((WorldNode::Goal, Visibility::Inherited))
                .id(),
        );
        let unmarked = app.world_mut().spawn(Visibility::Inherited).id();
        for (hidden, recording, nested) in [
            (false, false, false),
            (true, false, false),
            (false, false, false),
            (false, true, false),
            (false, true, true),
            (true, true, true),
            (false, true, true),
            (false, true, false),
        ] {
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = hidden;
            {
                let mut motion = app.world_mut().resource_mut::<Motion>();
                let pressed = recording && !motion.recording();
                motion.hold_input(recording, pressed);
                let open = motion.cycle_depth() > 0;
                motion.cycle_input(nested && !open, !nested && open, Vec::new());
                motion.tick(0.0, &[], [false; 4], true, false, Vec2::new(960.0, 640.0));
            }
            app.update();
            for &entity in controls.iter().chain(&header).chain(&islands) {
                let cycle = matches!(
                    app.world().get::<SceneNode>(entity),
                    Some(SceneNode::CycleLabel)
                ) || app
                    .world()
                    .get::<Island>(entity)
                    .is_some_and(|i| i.group == Group::Cycle);
                let end = matches!(
                    app.world().get::<SceneNode>(entity),
                    Some(SceneNode::EndCycleLabel)
                ) || app
                    .world()
                    .get::<Island>(entity)
                    .is_some_and(|i| i.group == Group::EndCycle);
                let canvas_only = matches!(
                    app.world().get::<SceneNode>(entity),
                    Some(
                        SceneNode::HubReturnLabel
                            | SceneNode::ClearInkLabel
                            | SceneNode::PenLabel
                            | SceneNode::LinkLabel
                            | SceneNode::ZoomLabel
                            | SceneNode::PanLabel
                            | SceneNode::FollowLabel
                            | SceneNode::ExportLabel
                            | SceneNode::TextLabel
                    )
                ) || app.world().get::<Island>(entity).is_some_and(|i| {
                    matches!(
                        i.group,
                        Group::HubReturn
                            | Group::ClearInk
                            | Group::Pen
                            | Group::Link
                            | Group::Zoom
                            | Group::Pan
                            | Group::Follow
                            | Group::Export
                            | Group::Text
                    )
                });
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&if hidden
                        || canvas_only
                        || (cycle && !recording)
                        || (end && (!recording || !nested))
                    {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    })
                );
            }
            for &entity in world.iter().chain([&unmarked]) {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&Visibility::Inherited)
                );
            }
        }
    }

    #[test]
    fn resized_background_mesh_is_published_in_the_same_frame_as_its_transform() {
        #[derive(Resource, Default)]
        struct Published(Vec<AssetId<Mesh>>);

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), plugin))
            .init_asset::<Mesh>()
            .init_resource::<Assets<ColorMaterial>>()
            .init_resource::<Motion>()
            .init_resource::<Preferences>()
            .init_resource::<Published>()
            .add_systems(
                Startup,
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<ColorMaterial>>| {
                    spawn(&mut commands, &mut meshes, &mut materials);
                },
            )
            .add_systems(
                PostUpdate,
                (|mut events: MessageReader<AssetEvent<Mesh>>,
                  mut published: ResMut<Published>| {
                    published.0.clear();
                    published
                        .0
                        .extend(events.read().filter_map(|event| match event {
                            AssetEvent::Added { id } | AssetEvent::Modified { id } => Some(*id),
                            _ => None,
                        }));
                })
                .after(bevy::asset::AssetEventSystems)
                .after(paint),
            );
        let size = Vec2::new(960.0, 640.0);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let camera = app.world().resource::<Motion>().pose(false).camera;
        let label = app
            .world_mut()
            .spawn((
                SceneNode::HoldLabel,
                Text2d::new("g / record"),
                Anchor::CENTER_LEFT,
                TextLayoutInfo {
                    size: Vec2::new(57.6, 14.4),
                    ..default()
                },
                Transform::from_translation((camera + scene::hold_position(size)).extend(101.0)),
            ))
            .id();
        app.update();
        let mut query = app.world_mut().query::<(&Island, &Mesh2d)>();
        let mesh = query
            .iter(app.world())
            .find(|(i, _)| i.group == Group::Hold)
            .unwrap()
            .1
            .0
            .id();
        for width in [93.6, 57.6, 122.4, 115.2, 57.6] {
            // A pause drains previous events. Consecutive resizes alone can hide
            // the bug because yesterday's Modified event extracts today's mesh.
            app.update();
            app.world_mut()
                .get_mut::<TextLayoutInfo>(label)
                .unwrap()
                .size
                .x = width;
            app.update();
            assert!(
                app.world().resource::<Published>().0.contains(&mesh),
                "new panel transform was submitted without its resized mesh (width {width})"
            );
        }
    }

    #[test]
    fn fitting_respects_left_center_and_right_anchors_without_enlarging_text() {
        let slot = Rect::from_corners(Vec2::ZERO, Vec2::splat(100.0));
        for (anchor, x) in [
            (Anchor::CENTER_LEFT, 10.0),
            (Anchor::CENTER, 50.0),
            (Anchor::CENTER_RIGHT, 90.0),
        ] {
            for width in [10.0, 80.0, 400.0] {
                let fit = fitting_scale(slot, Vec2::new(x, 50.0), &anchor, width);
                assert!(fit > 0.0 && fit <= 1.0);
                assert!(x - (0.5 + anchor.as_vec().x) * width * fit >= 0.0);
                assert!(x + (0.5 - anchor.as_vec().x) * width * fit <= 100.0);
            }
        }
    }
}

#[cfg(test)]
#[path = "hud_fullmap_tests.rs"]
mod fullmap_tests;
