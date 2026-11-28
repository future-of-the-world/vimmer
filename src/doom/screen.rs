//! Transient ink on the actual full-map paper; no second camera, image or background.
use super::{Session, plot::Plot};
use crate::{Preferences, art::BODY_INK, map_view::Projection, minimap::fullmap::FullmapPaper};
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, VertexAttributeValues},
    prelude::*,
    render::render_resource::PrimitiveTopology,
    text::FontSize,
    window::PrimaryWindow,
};

#[derive(Component)]
pub(super) struct Frame;

#[derive(Component)]
pub(super) enum Label {
    Title,
    Controls,
}

pub(super) struct Screen {
    root: Entity,
    pub(super) mesh: Handle<Mesh>,
    material: Handle<ColorMaterial>,
    plot: Option<Plot>,
    projection: Option<Projection>,
    pub dirty: bool,
}

impl Screen {
    pub fn new(
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ColorMaterial>,
        paper: Entity,
    ) -> Self {
        // One untextured, position-only mesh for the whole run. A degenerate
        // triangle keeps an all-paper frame valid on backends disallowing empty buffers.
        let mesh = meshes.add(
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0; 3]; 3])
            .with_inserted_indices(Indices::U32(vec![0, 1, 2])),
        );
        let material = materials.add(BODY_INK);
        // Paper is at 115. Put temporary marks above it but BELOW the user's ink,
        // Vimmy's marker, axes, and rulers. Children follow its camera/visibility.
        let root = commands
            .spawn((
                ChildOf(paper),
                Frame,
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material.clone()),
                Transform::from_xyz(0.0, 0.0, 0.5),
                Visibility::Inherited,
            ))
            .id();
        for (label, font_size) in [(Label::Title, 14.0), (Label::Controls, 12.0)] {
            commands.spawn((
                ChildOf(root),
                label,
                Text2d::default(),
                TextColor(crate::INK),
                TextFont {
                    font_size: FontSize::Px(font_size),
                    ..default()
                },
                TextLayout::justify(Justify::Center),
            ));
        }
        Self {
            root,
            mesh,
            material,
            plot: None,
            projection: None,
            dirty: true,
        }
    }

    pub fn close(
        &self,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ColorMaterial>,
    ) {
        commands.entity(self.root).despawn();
        meshes.remove(self.mesh.id());
        materials.remove(self.material.id());
    }
}

pub(super) fn paint(
    mut session: ResMut<Session>,
    paper: Single<&FullmapPaper>,
    window: Single<&Window, With<PrimaryWindow>>,
    prefs: Res<Preferences>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut labels: Query<(&Label, &mut Text2d, &mut Transform, &mut Visibility)>,
) {
    let Some(p) = paper.0 else { return };
    let Session {
        screen,
        play,
        paused,
        ..
    } = &mut *session;
    if screen.dirty || screen.projection != Some(p) {
        let mut mesh = meshes.get_mut(&screen.mesh).expect("live ink mesh");
        let Some(Indices::U32(mut indices)) = mesh.remove_indices() else {
            unreachable!("ink index buffer")
        };
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!("ink position buffer")
        };
        screen.plot.get_or_insert_with(|| Plot::new(p)).draw(
            play.pixels(),
            p,
            positions,
            &mut indices,
        );
        if positions.is_empty() {
            positions.resize(3, [0.0; 3]);
            indices.extend([0, 1, 2]);
        }
        mesh.insert_indices(Indices::U32(indices));
        screen.dirty = false;
        screen.projection = Some(p);
    }
    let size = window.size();
    let state = if play.finished {
        " / complete"
    } else if *paused {
        " / paused"
    } else if play.dead() {
        " / down"
    } else {
        ""
    };
    let sound = if prefs.muted {
        "M sound off"
    } else {
        "M sound on"
    };
    for (label, mut text, mut transform, mut visibility) in &mut labels {
        if prefs.controls_hidden {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        let (caption, y) = match label {
            Label::Title => (
                format!("Vimmerdoom / {}{state}", play.map_name),
                (size.y * 0.5 + p.content.max.y) * 0.5,
            ),
            Label::Controls => {
                let join = if size.x < 880.0 { "\n" } else { "   " };
                let caption = if play.finished || play.dead() {
                    format!("R restart   Tab hide   {sound}   Shift+Esc return")
                } else if *paused {
                    format!(
                        "Esc resume   R restart   L licenses   Tab hide{join}{sound}   Shift+Esc return"
                    )
                } else {
                    format!(
                        "WASD move   Left/Right turn   Space fire   E use   Tab hide{join}1-8 weapon   {sound}   Esc menu   Shift+Esc return"
                    )
                };
                (caption, (p.content.min.y - size.y * 0.5) * 0.5)
            }
        };
        if text.0 != caption {
            text.0 = caption;
        }
        transform.translation = Vec3::new(0.0, y, 8.0);
        transform.scale = Vec3::splat((size.x / 380.0).clamp(0.4, 1.0));
    }
}
