//! Presentation of the committed pen only. Recording previews and speculative
//! None work never change the vessel; actual script admission/commit does.
use crate::{Preferences, art, game::Game, motion::Motion};
use bevy::prelude::*;

const TRANSITION_SECONDS: f32 = 0.32;

#[derive(Component)]
pub struct Mouth {
    pub hollow: bool,
    pub color: Color,
}

#[derive(Resource)]
pub struct Vessel {
    level: f32,
    revision: Option<u64>,
    fill: Handle<Mesh>,
    fill_entity: Entity,
    rim_keyline: Handle<ColorMaterial>,
    rim: Handle<ColorMaterial>,
}

pub fn spawn(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
    parent: Entity,
) {
    let fill = meshes.add(art::vessel_fill(1.0));
    let rim_keyline = materials.add(Color::NONE);
    let rim = materials.add(Color::NONE);
    commands.spawn((
        Mesh2d(meshes.add(art::vessel_rim(3.2))),
        MeshMaterial2d(rim_keyline.clone()),
        Transform::from_xyz(0.0, 0.0, 0.025),
        ChildOf(parent),
    ));
    let fill_entity = commands
        .spawn((
            Mesh2d(fill.clone()),
            MeshMaterial2d(materials.add(art::BODY_INK)),
            Transform::from_xyz(0.0, 0.0, 0.02),
            Visibility::Inherited,
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Mesh2d(meshes.add(art::vessel_rim(1.4))),
        MeshMaterial2d(rim.clone()),
        Transform::from_xyz(0.0, 0.0, 0.03),
        ChildOf(parent),
    ));
    commands.insert_resource(Vessel {
        level: 1.0,
        revision: None,
        fill,
        fill_entity,
        rim_keyline,
        rim,
    });
}

fn advance(level: f32, down: bool, dt: f32, snap: bool) -> f32 {
    let target = if down { 1.0 } else { 0.0 };
    if snap || !dt.is_finite() || dt > 0.25 {
        return target;
    }
    let step = dt.max(0.0) / TRANSITION_SECONDS;
    level + (target - level).clamp(-step, step)
}

#[allow(clippy::too_many_arguments)]
pub fn animate(
    time: Res<Time>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    game: Res<Game>,
    mut vessel: ResMut<Vessel>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut fills: Query<&mut Visibility>,
    mouths: Query<(&Mouth, &MeshMaterial2d<ColorMaterial>)>,
) {
    let reset = vessel.revision != Some(game.revision);
    let level = advance(
        vessel.level,
        motion.pen_down(),
        time.delta_secs(),
        reset || motion.presentation_reduced(prefs.motion) || !motion.focused,
    );
    vessel.revision = Some(game.revision);
    if level == vessel.level && !reset {
        return;
    }
    vessel.level = level;
    *fills.get_mut(vessel.fill_entity).expect("vessel fill") = if level == 0.0 {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    if level > 0.0 {
        *meshes.get_mut(&vessel.fill).expect("vessel mesh") = art::vessel_fill(level);
    }
    // Only contour strokes remain when empty: no disk, tint or canvas cover.
    // The light keyline keeps that contour readable over already-inked cells.
    materials
        .get_mut(&vessel.rim_keyline)
        .expect("rim keyline")
        .color = Color::srgb_u8(0xE5, 0xE8, 0xDC).with_alpha(1.0 - level);
    materials.get_mut(&vessel.rim).expect("rim").color = art::BODY_INK.with_alpha(1.0 - level);
    for (mouth, handle) in &mouths {
        let alpha = if mouth.hollow { 1.0 - level } else { level };
        materials.get_mut(&handle.0).expect("mouth").color = mouth.color.with_alpha(alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> App {
        fn setup(
            mut commands: Commands,
            mut meshes: ResMut<Assets<Mesh>>,
            mut materials: ResMut<Assets<ColorMaterial>>,
        ) {
            art::spawn(&mut commands, &mut meshes, &mut materials);
        }
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .init_resource::<Motion>()
            .init_resource::<Preferences>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<ColorMaterial>>()
            .insert_resource(Game::new(1))
            .add_systems(Startup, setup)
            .add_systems(Update, animate);
        app.update();
        app
    }

    fn toggle(app: &mut App) {
        let mut motion = app.world_mut().resource_mut::<Motion>();
        let input = crate::command::Command::TogglePen.input(&mut motion);
        motion.handle_input(
            input,
            0.0,
            true,
            crate::motion::MotionMode::Full,
            Vec2::splat(1000.0),
        );
    }

    fn assert_mouths(app: &mut App, level: f32) {
        let mut query = app
            .world_mut()
            .query::<(&Mouth, &MeshMaterial2d<ColorMaterial>)>();
        let materials = app.world().resource::<Assets<ColorMaterial>>();
        let mut variants = [0; 2];
        for (mouth, handle) in query.iter(app.world()) {
            variants[usize::from(mouth.hollow)] += 1;
            let expected = if mouth.hollow { 1.0 - level } else { level };
            let material = materials.get(&handle.0).unwrap();
            assert_eq!(material.alpha_mode, bevy::sprite_render::AlphaMode2d::Blend);
            assert!((material.color.alpha() - expected).abs() < 0.001);
        }
        assert_eq!(variants, [1, 2]); // Original grin, outlined open O plus keyline.
    }

    #[test]
    fn vessel_follows_committed_not_recording_preview_and_resets_on_scene_change() {
        let mut app = app();
        {
            let mut m = app.world_mut().resource_mut::<Motion>();
            let input = crate::command::Command::Record.input(&mut m);
            m.handle_input(
                input,
                0.0,
                true,
                crate::motion::MotionMode::Full,
                Vec2::splat(1000.0),
            );
        }
        toggle(&mut app);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(80));
        app.update();
        assert_eq!(app.world().resource::<Vessel>().level, 1.0);
        assert_mouths(&mut app, 1.0);
        app.world_mut().resource_mut::<Motion>().interrupt();
        toggle(&mut app);
        app.update();
        assert!((app.world().resource::<Vessel>().level - 0.75).abs() < 0.001);
        assert_mouths(&mut app, 0.75);
        app.world_mut()
            .resource_mut::<Preferences>()
            .controls_hidden = true;
        app.update();
        assert!(
            (app.world().resource::<Vessel>().level - 0.5).abs() < 0.001,
            "Tab is visibility-only, not a vessel reset"
        );
        app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::Reduced;
        app.update();
        assert_eq!(app.world().resource::<Vessel>().level, 0.0);
        assert_mouths(&mut app, 0.0);
        let entity = app.world().resource::<Vessel>().fill_entity;
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Hidden
        );
        app.world_mut()
            .resource_mut::<Motion>()
            .reset(crate::world::Terrain::empty(), None, None);
        app.world_mut().resource_mut::<Game>().revision += 1;
        app.update();
        assert_eq!(app.world().resource::<Vessel>().level, 1.0);
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Inherited
        );
    }

    #[test]
    fn hollow_contours_have_no_interior_disk() {
        use bevy::mesh::VertexAttributeValues;
        for width in [1.4, 3.2] {
            let mesh = art::vessel_rim(width);
            let Some(VertexAttributeValues::Float32x3(vertices)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("rim positions");
            };
            assert!(
                vertices
                    .iter()
                    .all(|v| Vec2::new(v[0], v[1]).length() > 27.0)
            );
        }
    }

    #[test]
    fn vessel_geometry_keeps_valid_nonempty_gpu_buffers_at_every_fill() {
        for level in [0.0, 0.01, 0.5, 0.99, 1.0] {
            let mesh = art::vessel_fill(level);
            assert!(mesh.count_vertices() > 0);
            assert!(!mesh.indices().unwrap().is_empty());
        }
    }

    #[test]
    fn vessel_animation_reverses_continuously_and_snaps_for_reduced_motion() {
        let emptying = advance(1.0, false, 0.08, false);
        assert!((emptying - 0.75).abs() < 0.001);
        assert_eq!(advance(emptying, true, 0.08, false), 1.0);
        assert_eq!(advance(0.75, false, 0.01, true), 0.0);
        assert_eq!(advance(0.25, true, 0.01, true), 1.0);
        assert_eq!(advance(0.75, false, 2.0, false), 0.0);
    }
}
