//! CPU/ECS publication regressions, not GPU/presentation acceptance.
use super::*;
use crate::tests::{advance, mode_app};
use bevy::{camera::visibility::VisibilityPlugin, mesh::skinning::SkinnedMeshInverseBindposes};

fn app(mode: Mode) -> App {
    with_rendering(mode_app(mode))
}

pub(super) fn with_rendering(mut app: App) -> App {
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<Assets<AudioSource>>()
        .init_resource::<Assets<Font>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .init_resource::<minimap::fullmap::smoke::Smoke>()
        .add_plugins((TransformPlugin, VisibilityPlugin))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                minimap::fullmap::reconcile,
                paint,
                art::paint_ghost,
                scene::paint,
                ink::paint,
                minimap::paint,
                minimap::fullmap::paint,
                scene::world_visibility,
                hud::apply_visibility,
            )
                .chain()
                .after(game::update),
        );
    advance(&mut app, 0.0);
    app
}

fn world_owned(world: &World, mut entity: Entity) -> bool {
    loop {
        if world.get::<scene::WorldLayer>(entity).is_some() {
            return true;
        }
        let Some(parent) = world.get::<ChildOf>(entity) else {
            return false;
        };
        entity = parent.parent();
    }
}

// Compare all normal-world buffers against an independently prepared fresh view.
fn world_meshes(app: &mut App) -> Vec<Vec<u8>> {
    let mut query = app.world_mut().query::<(Entity, &Mesh2d)>();
    let assets = app.world().resource::<Assets<Mesh>>();
    let mut result = Vec::new();
    for (entity, handle) in query.iter(app.world()) {
        if !world_owned(app.world(), entity) {
            continue;
        }
        let mesh = assets.get(&handle.0).unwrap();
        let mut bytes = Vec::new();
        for (_, values) in mesh.attributes() {
            bytes.extend_from_slice(values.get_bytes());
        }
        if let Some(indices) = mesh.indices() {
            for index in indices.iter() {
                bytes.extend_from_slice(&(index as u64).to_le_bytes());
            }
        }
        result.push(bytes);
    }
    result.sort();
    result
}

fn assert_covered(app: &mut App) {
    let mut query = app.world_mut().query::<(Entity, &InheritedVisibility)>();
    let mut count = 0;
    for (entity, visibility) in query.iter(app.world()) {
        if world_owned(app.world(), entity) {
            assert!(
                !visibility.get(),
                "world descendant {entity:?} escaped its hidden parent"
            );
            count += 1;
        }
    }
    assert!(
        count > 15,
        "exercise grid, scenery, markers, ink and mascot descendants"
    );
    let mut headers = app
        .world_mut()
        .query::<(&SceneNode, &InheritedVisibility)>();
    for (node, visibility) in headers.iter(app.world()) {
        if matches!(node, SceneNode::Coordinates) {
            assert!(visibility.get());
        }
    }
}

fn assert_fresh_exit(app: &mut App, mode: Mode) {
    let motion = app.world().resource::<Motion>().clone();
    let size = app
        .world_mut()
        .query::<&Window>()
        .single(app.world())
        .unwrap()
        .size();
    let mut reference = self::app(mode);
    *reference.world_mut().resource_mut::<Motion>() = motion;
    tests::window_mut(&mut reference)
        .resolution
        .set(size.x, size.y);
    advance(&mut reference, 0.0);
    app.world_mut().resource_mut::<map_view::MapState>().active = false;
    advance(app, 0.0); // One update, no warmup/reveal delay.
    assert_eq!(world_meshes(app), world_meshes(&mut reference));
    let mut roots = app
        .world_mut()
        .query_filtered::<&InheritedVisibility, With<scene::WorldLayer>>();
    assert!(roots.iter(app.world()).all(|v| v.get()));
    let mut map_root = app
        .world_mut()
        .query_filtered::<&InheritedVisibility, With<minimap::fullmap::FullmapRoot>>();
    assert!(map_root.iter(app.world()).all(|v| !v.get()));
}

#[test]
fn covered_world_skips_buffers_then_publishes_clear_resize_and_rebased_state_together() {
    for mode in [Mode::Journey, Mode::Canvas, Mode::Level(0)] {
        let mut app = app(mode);
        let before = world_meshes(&mut app);
        app.world_mut().resource_mut::<map_view::MapState>().active = true;
        advance(&mut app, 0.0);
        assert_covered(&mut app);
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            motion.clear_ink();
            if mode == Mode::Canvas {
                motion.cell = [(1_i64 << 58) + 7, -(1_i64 << 59)];
            }
            let origin = motion.cell;
            motion.ink.record(origin, [2, 1]);
        }
        tests::window_mut(&mut app).resolution.set(440.0, 320.0);
        advance(&mut app, 0.0);
        assert_eq!(
            world_meshes(&mut app),
            before,
            "covered caches must not be rebuilt"
        );
        assert_covered(&mut app);
        assert_fresh_exit(&mut app, mode);
    }
}

fn enter(app: &mut App, mode: Mode) {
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
}

#[test]
fn covered_scene_generations_discard_old_ink_before_first_normal_reveal() {
    for next in [Mode::Journey, Mode::Level(0), Mode::Hub] {
        let mut app = app(Mode::Canvas);
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [3, 0]);
        advance(&mut app, 0.0);
        let before = world_meshes(&mut app);
        app.world_mut().resource_mut::<map_view::MapState>().active = true;
        advance(&mut app, 0.0);
        enter(&mut app, next);
        advance(&mut app, 0.0);
        if next != Mode::Hub {
            assert!(app.world().resource::<map_view::MapState>().active);
            assert_eq!(world_meshes(&mut app), before);
            assert_covered(&mut app);
        } else {
            assert!(!app.world().resource::<map_view::MapState>().active);
        }
        assert_fresh_exit(&mut app, next);
    }
}

#[test]
fn covered_retry_and_final_level_completion_publish_the_new_attempt_or_hub() {
    for success in [false, true] {
        let mut app = app(Mode::Level(0));
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [2, 0]);
        advance(&mut app, 0.0);
        let before = world_meshes(&mut app);
        let revision = app.world().resource::<Game>().revision;
        app.world_mut().resource_mut::<map_view::MapState>().active = true;
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        if success {
            app.world_mut().resource_mut::<Motion>().add_speed(3);
        }
        tests::tap(&mut app, &[KeyCode::KeyL]);
        advance(&mut app, 1.0); // Preserve the existing retry/advance notice interval.
        assert!(app.world().resource::<Game>().revision > revision);
        let mode = if success { Mode::Hub } else { Mode::Level(0) };
        assert_eq!(app.world().resource::<Game>().mode, mode);
        if !success {
            assert!(app.world().resource::<map_view::MapState>().active);
            assert_eq!(world_meshes(&mut app), before);
            assert_covered(&mut app);
        }
        assert_fresh_exit(&mut app, mode);
    }
}

#[test]
fn covered_none_work_stays_private_and_completion_reveals_only_current_ink_on_exit() {
    use crate::tests::{finish_recording, start_recording, tap};
    let mut app = app(Mode::Canvas);
    let before = world_meshes(&mut app);
    app.world_mut().resource_mut::<map_view::MapState>().active = true;
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    start_recording(&mut app);
    app.world_mut().resource_mut::<Motion>().add_speed(2);
    tap(&mut app, &[KeyCode::KeyG]);
    app.world_mut().resource_mut::<Motion>().add_speed(998);
    tap(&mut app, &[KeyCode::KeyG]);
    for key in [
        KeyCode::KeyL,
        KeyCode::KeyH,
        KeyCode::KeyG,
        KeyCode::KeyG,
        KeyCode::KeyL,
    ] {
        tap(&mut app, &[key]);
    }
    let revision = app.world().resource::<Motion>().ink.revision();
    finish_recording(&mut app);
    assert!(app.world().resource::<Motion>().replaying());
    for _ in 0..30 {
        advance(&mut app, 0.0);
        assert_eq!(world_meshes(&mut app), before);
        assert_covered(&mut app);
        let motion = app.world().resource::<Motion>();
        if !motion.replaying() {
            break;
        }
        assert_eq!(motion.ink.revision(), revision);
        assert_eq!(motion.moves(), 0);
    }
    assert!(!app.world().resource::<Motion>().replaying());
    assert_eq!(app.world().resource::<Motion>().moves(), 1);
    assert_fresh_exit(&mut app, Mode::Canvas);
}
