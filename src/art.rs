//! Tessellate the original SVG directly: one authored home for Vimmy's geometry.
//! This is deliberately a loader for our embedded asset's M/L/C/Q/Z + ellipse subset,
//! not a general SVG renderer. Unsupported edits fail loudly instead of disappearing.

use bevy::{
    asset::RenderAssetUsages, mesh::Indices, prelude::*, render::render_resource::PrimitiveTopology,
};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexBuffers,
    path::{
        Path, Winding,
        builder::BorderRadii,
        math::{Angle, Box2D, point, vector},
    },
};
use svgtypes::PathSegment;

use crate::SceneNode;
#[cfg(any(feature = "ink-primitives", test))]
#[path = "ink_primitives.rs"]
mod primitives;

const SVG: &str = include_str!("../assets/vimmy.svg");
pub(crate) use crate::ink_svg::INK_RADIUS;
pub const BODY_INK: Color = {
    let [r, g, b] = crate::ink_svg::BODY_RGB;
    Color::srgb_u8(r, g, b)
};
pub const GRID_COLOR: Color = Color::srgba_u8(0xC4, 0xC7, 0xC1, 166);
pub const GRID_OFFSET: Vec2 = Vec2::new(40.0, -10.0);

struct Shape {
    mesh: Mesh,
    color: Color,
    part: usize,
    pupil_center: Option<Vec2>,
}

fn attr(node: roxmltree::Node<'_, '_>, name: &str) -> f32 {
    node.attribute(name)
        .expect("embedded SVG attribute exists")
        .parse()
        .expect("embedded SVG numbers are valid")
}

fn path(node: roxmltree::Node<'_, '_>) -> Path {
    let mut builder = Path::builder();
    if node.has_tag_name("ellipse") {
        builder.add_ellipse(
            point(attr(node, "cx"), attr(node, "cy")),
            vector(attr(node, "rx"), attr(node, "ry")),
            Angle::zero(),
            Winding::Positive,
        );
    } else {
        let mut open = false;
        for segment in svgtypes::PathParser::from(node.attribute("d").expect("path data")) {
            match segment.expect("valid embedded SVG path") {
                PathSegment::MoveTo { abs: true, x, y } => {
                    if open {
                        builder.end(false);
                    }
                    builder.begin(point(x as f32, y as f32));
                    open = true;
                }
                PathSegment::LineTo { abs: true, x, y } => {
                    builder.line_to(point(x as f32, y as f32));
                }
                PathSegment::CurveTo {
                    abs: true,
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    builder.cubic_bezier_to(
                        point(x1 as f32, y1 as f32),
                        point(x2 as f32, y2 as f32),
                        point(x as f32, y as f32),
                    );
                }
                PathSegment::Quadratic {
                    abs: true,
                    x1,
                    y1,
                    x,
                    y,
                } => {
                    builder.quadratic_bezier_to(
                        point(x1 as f32, y1 as f32),
                        point(x as f32, y as f32),
                    );
                }
                PathSegment::ClosePath { .. } => {
                    builder.end(true);
                    open = false;
                }
                other => panic!("Unsupported command in embedded Vimmy SVG: {other:?}"),
            }
        }
        if open {
            builder.end(false);
        }
    }
    builder.build()
}

fn mesh(path: &Path, pivot: Vec2, flip_y: bool, stroke: Option<f32>) -> Mesh {
    let _span = crate::profile::span(crate::profile::Stage::Lyon);
    let mut geometry: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
    if let Some(width) = stroke {
        StrokeTessellator::new()
            .tessellate_path(
                path,
                &StrokeOptions::default()
                    .with_line_width(width)
                    .with_line_cap(LineCap::Round)
                    .with_tolerance(0.05),
                &mut BuffersBuilder::new(&mut geometry, |vertex: StrokeVertex<'_, '_>| {
                    vertex.position().to_array()
                }),
            )
            .expect("embedded stroke tessellates");
    } else {
        FillTessellator::new()
            .tessellate_path(
                path,
                &FillOptions::default()
                    .with_fill_rule(FillRule::NonZero)
                    .with_tolerance(0.05),
                &mut BuffersBuilder::new(&mut geometry, |vertex: FillVertex<'_>| {
                    vertex.position().to_array()
                }),
            )
            .expect("embedded silhouette tessellates");
    }
    let positions: Vec<[f32; 3]> = geometry
        .vertices
        .iter()
        .map(|p| {
            let y = p[1] - pivot.y;
            [p[0] - pivot.x, if flip_y { -y } else { y }, 0.0]
        })
        .collect();
    if flip_y {
        for triangle in geometry.indices.as_chunks_mut::<3>().0 {
            triangle.swap(1, 2);
        }
    }
    let count = positions.len();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
    .with_inserted_indices(Indices::U32(geometry.indices))
}

fn shapes() -> Vec<Shape> {
    let doc = roxmltree::Document::parse(SVG).expect("embedded Vimmy SVG parses");
    doc.descendants()
        .filter(|n| n.has_tag_name("ellipse") || n.has_tag_name("path"))
        .map(|node| {
            let group = node.ancestors().find_map(|n| n.attribute("id"));
            let (part, pivot) = match group {
                Some("vimmy-left-eye") => (3, Vec2::new(38.0, 52.0)),
                Some("vimmy-right-eye") => (4, Vec2::new(59.0, 52.0)),
                Some("vimmy-face") => (2, Vec2::new(49.0, 57.0)),
                Some("vimmy-open-mouth") => (5, Vec2::new(49.0, 57.0)),
                Some("vimmy-body") => (1, Vec2::new(49.0, 57.0)),
                other => panic!("Unknown embedded art group: {other:?}"),
            };
            let stroked = node.attribute("fill") == Some("none");
            let color_text = node
                .attribute(if stroked { "stroke" } else { "fill" })
                .expect("SVG color");
            let color = Srgba::hex(color_text).expect("SVG hex color");
            let opacity = node
                .attribute("opacity")
                .map_or(1.0, |x| x.parse::<f32>().expect("SVG opacity"));
            Shape {
                mesh: mesh(
                    &path(node),
                    pivot,
                    true,
                    stroked.then(|| attr(node, "stroke-width")),
                ),
                color: Color::from(color).with_alpha(opacity),
                part,
                pupil_center: (node.attribute("class") == Some("pupil"))
                    .then(|| Vec2::new(attr(node, "cx") - pivot.x, pivot.y - attr(node, "cy"))),
            }
        })
        .collect()
}

pub(crate) const LINK_EYE_HEIGHT: f32 = 1.2;

#[derive(Component)]
pub(crate) enum LinkArt {
    Smile,
    OpenMouth,
    Pupil(Vec2),
    Ghost,
}

pub(crate) fn paint_ghost(
    game: Res<crate::Game>,
    chords: Res<crate::input::DirectionChords>,
    motion: Res<crate::motion::Motion>,
    mut parts: Query<(&LinkArt, &mut Visibility, &mut Transform)>,
) {
    let ghost = chords.canvas_ghost(&game, &motion);
    let active = ghost.is_some();
    let offset = ghost.map_or(Vec2::ZERO, |point| {
        let player = crate::minimap::public_player(&motion);
        (crate::world::relative(point.cell, player.cell) + point.fraction() - player.fraction)
            * crate::motion::CELL
    });
    // Undo the startled eyes' vertical stretch so diagonals point at the ghost.
    let gaze = offset
        .try_normalize()
        .map(|dir| dir * 1.38 / Vec2::new(1.0, LINK_EYE_HEIGHT));
    for (part, mut visibility, mut transform) in &mut parts {
        let show = match part {
            LinkArt::Smile => !active,
            LinkArt::OpenMouth => active,
            LinkArt::Pupil(center) => {
                let shift = gaze.map_or(Vec2::ZERO, |target| target - *center);
                transform.translation.x = shift.x;
                transform.translation.y = shift.y;
                true
            }
            LinkArt::Ghost => {
                if active {
                    transform.translation = offset.extend(-0.1);
                }
                active
            }
        };
        visibility.set_if_neq(if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    let layer = crate::scene::world_layer(commands);
    let body = commands
        .spawn((
            SceneNode::Body,
            ChildOf(layer),
            Transform::from_xyz(0.0, 0.0, 10.0),
            Visibility::Inherited,
        ))
        .id();
    let face = commands
        .spawn((
            SceneNode::Face,
            Transform::from_xyz(0.0, 0.0, 0.1),
            Visibility::Inherited,
            ChildOf(body),
        ))
        .id();
    let left_eye = commands
        .spawn((
            SceneNode::Eye,
            Transform::from_xyz(-11.0, 5.0, 0.1),
            Visibility::Inherited,
            ChildOf(face),
        ))
        .id();
    let right_eye = commands
        .spawn((
            SceneNode::Eye,
            Transform::from_xyz(10.0, 5.0, 0.1),
            Visibility::Inherited,
            ChildOf(face),
        ))
        .id();
    let parents = [body, body, face, left_eye, right_eye, face];
    for (index, shape) in shapes().into_iter().enumerate() {
        if !cfg!(feature = "ghost") && shape.part == 5 {
            continue;
        }
        let mesh = Mesh2d(meshes.add(shape.mesh));
        if cfg!(feature = "ghost") && shape.part == 1 {
            // The pale rim keeps the shadow legible over existing charcoal ink.
            let ghost = commands
                .spawn((
                    LinkArt::Ghost,
                    mesh.clone(),
                    MeshMaterial2d(materials.add(shape.color.with_alpha(0.35))),
                    Visibility::Hidden,
                    ChildOf(body),
                ))
                .id();
            commands.spawn((
                Mesh2d(meshes.add(Annulus::new(INK_RADIUS - 0.5, INK_RADIUS + 1.5))),
                MeshMaterial2d(materials.add(Color::srgba_u8(0xe5, 0xe8, 0xdc, 200))),
                Transform::from_xyz(0.0, 0.0, 0.01),
                ChildOf(ghost),
            ));
        }
        let mut part = commands.spawn((
            mesh,
            MeshMaterial2d(materials.add(shape.color)),
            Transform::from_xyz(0.0, 0.0, index as f32 * 0.001),
            ChildOf(parents[shape.part]),
        ));
        if !cfg!(feature = "ghost") {
            continue;
        }
        if let Some(center) = shape.pupil_center {
            part.insert(LinkArt::Pupil(center));
        } else if shape.part == 2 {
            part.insert(LinkArt::Smile);
        } else if shape.part == 5 {
            part.insert((LinkArt::OpenMouth, Visibility::Hidden));
        }
    }
}

/// Opaque, full-width ink capsules. Overlaps form one solid silhouette, including
/// at corners and crossings; no alpha accumulation or shadow reveals a moving body.
pub fn ink_mesh(segments: &[(Vec2, Vec2)]) -> Mesh {
    #[cfg(feature = "ink-primitives")]
    {
        primitives::ink_mesh(segments)
    }
    #[cfg(not(feature = "ink-primitives"))]
    {
        union_ink_mesh(segments)
    }
}

#[cfg(any(not(feature = "ink-primitives"), test))]
fn union_ink_mesh(segments: &[(Vec2, Vec2)]) -> Mesh {
    let mut builder = Path::builder();
    for &(a, b) in segments {
        for center in [a, b] {
            builder.add_circle(point(center.x, center.y), INK_RADIUS, Winding::Positive);
        }
        let delta = b - a;
        if let Some(direction) = delta.try_normalize() {
            let normal = Vec2::new(-direction.y, direction.x) * INK_RADIUS;
            builder.begin(point((a + normal).x, (a + normal).y));
            for p in [a - normal, b - normal, b + normal] {
                builder.line_to(point(p.x, p.y));
            }
            builder.end(true);
        }
    }
    mesh(&builder.build(), Vec2::ZERO, false, None)
}

pub fn arrow_mesh() -> Mesh {
    let mut builder = Path::builder();
    builder.begin(point(-4.0, 0.0));
    builder.line_to(point(4.0, 0.0));
    builder.end(false);
    builder.begin(point(1.0, -3.0));
    builder.line_to(point(4.0, 0.0));
    builder.line_to(point(1.0, 3.0));
    builder.end(false);
    mesh(&builder.build(), Vec2::ZERO, false, Some(1.0))
}

/// One bounded mesh behind the character and HUD, rather than overlay gizmos.
pub fn grid_mesh(bounds: [i32; 4]) -> Mesh {
    let [left, right, bottom, top] = bounds;
    let x = |n: i32| n as f32 * crate::motion::CELL + GRID_OFFSET.x;
    let y = |n: i32| n as f32 * crate::motion::CELL + GRID_OFFSET.y;
    let mut builder = Path::builder();
    for i in left..=right {
        builder.add_rectangle(
            &Box2D::new(point(x(i) - 0.5, y(bottom)), point(x(i) + 0.5, y(top))),
            Winding::Positive,
        );
    }
    for i in bottom..=top {
        builder.add_rectangle(
            &Box2D::new(point(x(left), y(i) - 0.5), point(x(right), y(i) + 0.5)),
            Winding::Positive,
        );
    }
    mesh(&builder.build(), Vec2::ZERO, false, None)
}

pub fn blocks_mesh(centers: &[Vec2], detail: bool) -> Mesh {
    let mut builder = Path::builder();
    for &c in centers {
        let (min, max, radius) = if detail {
            (
                point(c.x - 25.0, c.y + 24.0),
                point(c.x + 25.0, c.y + 26.0),
                1.0,
            )
        } else {
            (
                point(c.x - 32.0, c.y - 32.0),
                point(c.x + 32.0, c.y + 32.0),
                6.0,
            )
        };
        builder.add_rounded_rectangle(
            &Box2D::new(min, max),
            &BorderRadii::new(radius),
            Winding::Positive,
        );
    }
    mesh(&builder.build(), Vec2::ZERO, false, None)
}

pub fn target_mesh() -> Mesh {
    let mut builder = Path::builder();
    builder.add_rounded_rectangle(
        &Box2D::new(point(-33.0, -33.0), point(33.0, 33.0)),
        &BorderRadii::new(9.0),
        Winding::Positive,
    );
    builder.begin(point(0.0, 7.0));
    builder.line_to(point(7.0, 0.0));
    builder.line_to(point(0.0, -7.0));
    builder.line_to(point(-7.0, 0.0));
    builder.end(true);
    mesh(&builder.build(), Vec2::ZERO, false, Some(2.0))
}

/// Quiet gray return tile: a doorway, distinct from the sage mission diamond.
pub fn hub_mesh() -> Mesh {
    let mut builder = Path::builder();
    builder.add_rounded_rectangle(
        &Box2D::new(point(-33.0, -33.0), point(33.0, 33.0)),
        &BorderRadii::new(9.0),
        Winding::Positive,
    );
    builder.add_rectangle(
        &Box2D::new(point(-8.0, -12.0), point(8.0, 12.0)),
        Winding::Positive,
    );
    builder.begin(point(3.0, 0.0));
    builder.line_to(point(5.0, 0.0));
    builder.end(false);
    mesh(&builder.build(), Vec2::ZERO, false, Some(2.0))
}

/// Inline key outline centered on the eleventh cell of a 12 px monospaced label.
pub fn follow_key(
    commands: &mut Commands,
    parent: Entity,
    meshes: &mut Assets<Mesh>,
    ink: Handle<ColorMaterial>,
) {
    let mut builder = Path::builder();
    builder.add_rounded_rectangle(
        &Box2D::new(point(-6.5, -6.5), point(6.5, 6.5)),
        &BorderRadii::new(2.5),
        Winding::Positive,
    );
    commands.spawn((
        ChildOf(parent),
        Mesh2d(meshes.add(mesh(&builder.build(), Vec2::ZERO, false, Some(0.9)))),
        MeshMaterial2d(ink),
        Transform::from_xyz(10.5 * 7.2, 0.0, 0.1),
    ));
}

pub fn key_mesh() -> Mesh {
    rounded_panel_mesh(Vec2::splat(26.0), 6.0)
}

pub fn rounded_panel_mesh(size: Vec2, radius: f32) -> Mesh {
    let half = size * 0.5;
    let mut builder = Path::builder();
    builder.add_rounded_rectangle(
        &Box2D::new(point(-half.x, -half.y), point(half.x, half.y)),
        &BorderRadii::new(radius.min(half.min_element())),
        Winding::Positive,
    );
    mesh(&builder.build(), Vec2::ZERO, false, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circular_svg_tessellates_original_face_and_hollow_mouth_variant() {
        let shapes = shapes();
        assert_eq!(shapes.len(), 7);
        let doc = roxmltree::Document::parse(SVG).unwrap();
        let body = doc
            .descendants()
            .find(|n| n.has_tag_name("ellipse"))
            .unwrap();
        assert_eq!(
            (attr(body, "rx"), attr(body, "ry")),
            (INK_RADIUS, INK_RADIUS)
        );
        assert_eq!(shapes[0].color, BODY_INK);
        for shape in shapes {
            assert!(shape.mesh.count_vertices() >= 3);
            assert!(shape.mesh.indices().unwrap().len() >= 3);
            assert_eq!(shape.mesh.indices().unwrap().len() % 3, 0);
        }
    }

    #[test]
    fn face_keeps_original_geometry_colors_and_relative_spacing() {
        let doc = roxmltree::Document::parse(SVG).unwrap();
        let face = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("vimmy-face"))
            .unwrap();
        let eyes: Vec<_> = face
            .descendants()
            .filter(|n| {
                n.has_tag_name("ellipse")
                    && n.ancestors().any(|group| {
                        matches!(
                            group.attribute("id"),
                            Some("vimmy-left-eye" | "vimmy-right-eye")
                        )
                    })
            })
            .collect();
        let expected = [
            (38.0, 52.0, 5.0, 6.0, "#E5E8DC"),
            (38.6, 52.7, 2.1, 3.0, "#242B26"),
            (59.0, 52.0, 5.0, 6.0, "#E5E8DC"),
            (59.6, 52.7, 2.1, 3.0, "#242B26"),
        ];
        assert_eq!(eyes.len(), expected.len());
        for (eye, (x, y, rx, ry, color)) in eyes.into_iter().zip(expected) {
            assert_eq!(
                (
                    attr(eye, "cx"),
                    attr(eye, "cy"),
                    attr(eye, "rx"),
                    attr(eye, "ry")
                ),
                (x, y, rx, ry)
            );
            assert_eq!(eye.attribute("fill"), Some(color));
        }
        let grin = face.descendants().find(|n| n.has_tag_name("path")).unwrap();
        assert_eq!(grin.attribute("d"), Some("M44 64.5 Q48.5 68 53 64"));
        assert_eq!(grin.attribute("stroke"), Some("#BBC5B1"));
        assert_eq!(attr(grin, "stroke-width"), 1.7);
        let open = face
            .descendants()
            .find(|n| n.attribute("id") == Some("vimmy-open-mouth"))
            .unwrap();
        let strokes: Vec<_> = open
            .children()
            .filter(|n| n.has_tag_name("ellipse"))
            .collect();
        assert_eq!(strokes.len(), 1);
        let stroke = strokes[0];
        assert_eq!(stroke.attribute("fill"), Some("none"));
        assert_eq!(stroke.attribute("stroke"), grin.attribute("stroke"));
        assert_eq!(attr(stroke, "stroke-width"), attr(grin, "stroke-width"));
        assert_eq!((attr(stroke, "cx"), attr(stroke, "cy")), (49.0, 65.0));
        assert!(attr(stroke, "ry") > attr(stroke, "rx"));
    }

    #[test]
    fn ink_capsules_have_full_body_width_and_finite_rounded_geometry() {
        use bevy::mesh::VertexAttributeValues;
        for end in [Vec2::ZERO, Vec2::Y * 80.0, Vec2::new(-80.0, 80.0)] {
            let ink = ink_mesh(&[(Vec2::ZERO, end)]);
            let Some(VertexAttributeValues::Float32x3(positions)) =
                ink.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("ink positions");
            };
            let mut min = Vec2::splat(f32::INFINITY);
            let mut max = Vec2::splat(f32::NEG_INFINITY);
            for p in positions {
                let p = Vec2::new(p[0], p[1]);
                assert!(p.is_finite());
                min = min.min(p);
                max = max.max(p);
            }
            assert!(
                (min - (Vec2::ZERO.min(end) - Vec2::splat(INK_RADIUS)))
                    .abs()
                    .max_element()
                    < 0.1
            );
            assert!(
                (max - (Vec2::ZERO.max(end) + Vec2::splat(INK_RADIUS)))
                    .abs()
                    .max_element()
                    < 0.1
            );
        }
    }

    #[test]
    fn arrows_and_visible_grid_have_finite_geometry() {
        for mesh in [arrow_mesh(), grid_mesh([-9, 9, -6, 6])] {
            assert!(mesh.count_vertices() > 4);
            assert!(mesh.count_vertices() < 20_000);
        }
    }

    #[test]
    fn procedural_blocks_and_target_have_bounded_geometry() {
        let centers = [Vec2::ZERO, Vec2::new(-80.0, 110.0)];
        for mesh in [
            blocks_mesh(&centers, false),
            blocks_mesh(&centers, true),
            target_mesh(),
            hub_mesh(),
        ] {
            assert!(mesh.count_vertices() >= 4);
            assert!(mesh.count_vertices() < 1000);
        }
        assert_eq!(blocks_mesh(&[], false).count_vertices(), 0);
    }

    #[test]
    fn keycaps_are_real_rounded_meshes() {
        assert!(key_mesh().count_vertices() > 4);
    }
}
