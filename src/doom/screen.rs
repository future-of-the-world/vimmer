//! Transient ink on the actual full-map paper; no second camera, image or background.
use super::{Session, plot::Plot};
use crate::{
    Preferences,
    map_view::Projection,
    minimap::fullmap::{FullmapPaper, temporary_ink},
};
use bevy::{prelude::*, text::FontSize, window::PrimaryWindow};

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
    halo: Handle<Mesh>,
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
        let [halo, mesh] = std::array::from_fn(|_| meshes.reserve_handle());
        let material = materials.add(Color::WHITE);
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
        commands.spawn((
            ChildOf(root),
            Mesh2d(halo.clone()),
            MeshMaterial2d(material.clone()),
            Transform::from_xyz(0.0, 0.0, -0.25),
            Visibility::Inherited,
        ));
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
            halo,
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
        meshes.remove(self.halo.id());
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
        let segments = screen
            .plot
            .get_or_insert_with(|| Plot::new(p))
            .draw(play.pixels(), p);
        let [halo, ink] = temporary_ink(p, segments, &mut meshes, [&screen.halo, &screen.mesh]);
        meshes
            .insert(screen.halo.id(), halo)
            .expect("live halo handle");
        meshes
            .insert(screen.mesh.id(), ink)
            .expect("live ink handle");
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
