use super::*;
use crate::tests::{advance, mode_app};

#[cfg(feature = "doom")]
#[test]
fn doom_hatching_matches_fullmap_layers_across_reused_frames() {
    let p = Projection {
        content: Rect::from_center_size(Vec2::ZERO, Vec2::new(960., 720.)),
        pitch: 4.,
        origin: [0, 0],
        center: Vec2::new(0.5, -0.5),
        dimensions: None,
    };
    let mut meshes = Assets::<Mesh>::default();
    let handles: [Handle<Mesh>; 2] = std::array::from_fn(|_| meshes.reserve_handle());
    let lines: Vec<_> = (0..200)
        .map(|i| {
            let a = Vec2::new(-100., i as f32 * 0.5 - 50.);
            (a, a + Vec2::X * (i as f32 * 0.5))
        })
        .collect();
    let clipped = [(Vec2::new(-230., 0.), Vec2::new(30., 0.))];
    for frame in [&lines[..], &lines[..5], &clipped, &[], &lines[..]] {
        let expected = map_ink::layers(grid(p), frame, p.content, p.sample_count())
            .0
            .map(nonempty);
        let actual = temporary_ink(p, frame, &mut meshes, handles.each_ref());
        for ((mesh, reference), handle) in actual.into_iter().zip(expected).zip(&handles) {
            for attr in [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_COLOR] {
                assert_eq!(
                    mesh.attribute(attr).unwrap().get_bytes(),
                    reference.attribute(attr).unwrap().get_bytes()
                );
            }
            assert!(
                mesh.indices()
                    .unwrap()
                    .iter()
                    .eq(reference.indices().unwrap().iter())
            );
            meshes.insert(handle.id(), mesh).unwrap();
        }
    }
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    spawn(&mut commands, &mut meshes, &mut materials);
}
fn app() -> App {
    let mut app = mode_app(Mode::Level(0));
    app.init_resource::<smoke::Smoke>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (reconcile, paint).chain().after(crate::game::update),
        );
    app.world_mut().resource_mut::<MapState>().active = true;
    advance(&mut app, 0.0);
    app
}
#[test]
fn escape_hint_closes_fullmap_without_arming_hub_return() {
    for mode in [Mode::Level(0), Mode::Canvas] {
        let mut app = app();
        enter_mode(&mut app, mode);
        advance(&mut app, 0.0);
        let mut nodes = app.world_mut().query::<(&FullNode, &Text2d)>();
        let exit = nodes
            .iter(app.world())
            .find(|(node, _)| matches!(node, FullNode::Text(4)))
            .unwrap();
        assert_eq!(exit.1.0, "esc / return to minimap");
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        advance(&mut app, 0.0);
        assert!(!app.world().resource::<MapState>().active);
        for _ in 0..5 {
            advance(&mut app, 0.25);
        }
        let game = app.world().resource::<Game>();
        assert_eq!(game.mode, mode);
        assert!(!game.action_active(HeldAction::Hub));
    }
}

#[test]
fn canvas_playback_leaves_the_fullmap_escape_hint_unchanged() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    app.world_mut()
        .resource_mut::<crate::buffer::TextBuffer>()
        .paste("ll");
    advance(&mut app, 0.0);

    assert!(app.world().resource::<MapState>().active);
    assert!(app.world().resource::<Motion>().script_step());
    let mut rows = app.world_mut().query::<(&FullNode, &Text2d)>();
    let (_, label) = rows
        .iter(app.world())
        .find(|(node, _)| matches!(node, FullNode::Text(4)))
        .unwrap();
    assert_eq!(label.0, "esc / return to minimap");
}

#[test]
fn held_clear_replaces_fullmap_ink_without_changing_terrain_projection_or_scene() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([0, 0], [3, 3]);
    advance(&mut app, 0.0);
    let terrain = app.world().resource::<Layers>().terrain_key;
    let rebuilds = app.world().resource::<Layers>().terrain_rebuilds;
    let old_ink = app.world().resource::<Layers>().ink_key.unwrap();
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Backspace);
    advance(&mut app, 0.0);
    for _ in 0..2 {
        advance(&mut app, 0.25);
    }
    let size = crate::tests::window_mut(&mut app).size();
    let mut nodes = app
        .world_mut()
        .query::<(&FullNode, &Text2d, &Transform, &Anchor)>();
    let (_, text, transform, anchor) = nodes
        .iter(app.world())
        .find(|(node, ..)| matches!(node, FullNode::Text(4)))
        .unwrap();
    let camera = app.world().resource::<Motion>().pose(false).camera;
    assert_eq!(text.0, "del / hold to clear  50%");
    assert_eq!(*anchor, Anchor::CENTER_RIGHT);
    assert_eq!(
        transform.translation.truncate(),
        camera + map_view::footer_layout(size).exit
    );
    assert!(transform.scale.x > 0.0);

    for _ in 0..2 {
        advance(&mut app, 0.25);
    }
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    let (_, text, ..) = nodes
        .iter(app.world())
        .find(|(node, ..)| matches!(node, FullNode::Text(4)))
        .unwrap();
    assert_eq!(text.0, "esc / return to minimap");
    let layers = app.world().resource::<Layers>();
    assert_eq!(layers.terrain_key, terrain);
    assert_eq!(layers.terrain_rebuilds, rebuilds);
    let ink = layers.ink_key.unwrap();
    assert_eq!(ink.attempt, old_ink.attempt);
    assert!(ink.revision > old_ink.revision);
    assert!(ink.tip.is_none());
    // The ink pass has only its offscreen nonempty-buffer placeholder; the
    // independently drawn player/crosshair remain in the dynamic pass.
    assert_eq!(
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&layers.meshes[1])
            .unwrap()
            .count_vertices(),
        4
    );
    assert!(
        app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-5, 5, -5, 5])
            .is_empty()
    );
}

#[cfg(feature = "ghost")]
#[test]
fn fullmap_cycle_preview_changes_only_the_dynamic_marker_layer() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    let before = mesh_positions(&app);
    crate::tests::start_recording(&mut app);
    crate::tests::tap(&mut app, &[KeyCode::KeyK]);
    let key = app.world().resource::<Layers>().dynamic_key.unwrap();
    assert_eq!(key.ghost, Some(Position::whole([0, 1])));
    assert_eq!(key.player.cell, [0, 0]);
    let during = mesh_positions(&app);
    assert_eq!(before[..2], during[..2]);
    assert_ne!(before[2], during[2]);
    crate::tests::tap(&mut app, &[KeyCode::KeyC]);
    assert_eq!(mesh_positions(&app), before);
}

#[test]
fn canvas_fullmap_has_no_mission_or_hub_markers_and_clears_cached_visit_ink() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    let layers = app.world().resource::<Layers>();
    let p = layers.terrain_key.unwrap().1;
    assert!(p.dimensions.is_none());
    let motion = app.world().resource::<Motion>();
    let canvas = dynamic(p, motion, None, false, true, None);
    assert!(!canvas.colors.contains(&SAGE.to_linear().to_f32_array()));
    // Only the 16-sided player body uses dark ink, without a doorway glyph.
    assert_eq!(
        canvas
            .colors
            .iter()
            .filter(|c| **c == INK.to_linear().to_f32_array())
            .count(),
        16
    );
    let player = dynamic(p, motion, Some([2, 2]), true, true, None);
    assert!(player.colors.contains(&SAGE.to_linear().to_f32_array()));
    assert!(canvas.positions.len() < player.positions.len());
    let level = dynamic(p, motion, Some([2, 2]), false, true, None);
    assert!(level.colors.contains(&SAGE.to_linear().to_f32_array()));
    assert_eq!(
        level
            .colors
            .iter()
            .filter(|c| **c == INK.to_linear().to_f32_array())
            .count(),
        16,
        "a Levels target does not add a starting-cell doorway"
    );
    let meshes = app.world().resource::<Assets<Mesh>>();
    let bevy::mesh::VertexAttributeValues::Float32x4(colors) = meshes
        .get(&layers.meshes[2])
        .unwrap()
        .attribute(Mesh::ATTRIBUTE_COLOR)
        .unwrap()
    else {
        panic!("dynamic colors")
    };
    assert_eq!(colors, &canvas.colors);
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([0, 0], [4, 4]);
    advance(&mut app, 0.0);
    let drawn = app.world().resource::<Layers>().ink_key.unwrap();
    assert!(drawn.revision > 0);
    enter_mode(&mut app, Mode::Hub);
    assert!(!app.world().resource::<MapState>().active);
    enter_mode(&mut app, Mode::Canvas);
    app.world_mut().resource_mut::<MapState>().active = true;
    advance(&mut app, 0.0);
    let clean = app.world().resource::<Layers>().ink_key.unwrap();
    assert_eq!(clean.revision, 0);
    assert_ne!(drawn.attempt, clean.attempt);
    assert_eq!(clean.attempt, app.world().resource::<Game>().revision);
}

#[test]
fn fixed_overview_terrain_cache_is_independent_and_attempt_reset_replaces_ink_same_update() {
    let mut app = app();
    app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Overview;
    let before = app.world().resource::<Layers>().terrain_rebuilds;
    let ink_before = app.world().resource::<Layers>().ink_rebuilds;
    app.world_mut().resource_mut::<Motion>().cell = [1, 0];
    advance(&mut app, 0.0);
    assert_eq!(app.world().resource::<Layers>().terrain_rebuilds, before);
    assert_eq!(app.world().resource::<Layers>().ink_rebuilds, ink_before);
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([0, 0], [3, 0]);
    advance(&mut app, 0.0);
    assert_eq!(app.world().resource::<Layers>().terrain_rebuilds, before);
    assert_eq!(
        app.world().resource::<Layers>().ink_rebuilds,
        ink_before + 1
    );
    app.world_mut()
        .resource_scope(|world, mut game: Mut<Game>| {
            world.resource_scope(|world, levels: Mut<Levels>| {
                world.resource_scope(|world, mut motion: Mut<Motion>| {
                    game.enter(
                        Mode::Level(0),
                        &levels,
                        &mut motion,
                        &mut world.resource_mut::<Mission>(),
                    );
                });
            });
        });
    advance(&mut app, 0.0);
    let layers = app.world().resource::<Layers>();
    assert_eq!(
        layers.ink_key.unwrap().attempt,
        app.world().resource::<Game>().revision
    );
    assert_eq!(layers.terrain_rebuilds, before + 1);
    assert_eq!(
        app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-1, 5, -1, 1]),
        vec![(Vec2::ZERO, Vec2::ZERO)]
    );
}
#[test]
fn rectangular_fractional_projection_clips_all_geometry_and_shared_tip_pass_preserves_crossings() {
    let p = Projection {
        content: Rect::from_corners(Vec2::new(-123.0, -71.0), Vec2::new(201.0, 91.0)),
        origin: [0, 0],
        center: Vec2::new(3.375, 2.625),
        pitch: 32.0,
        dimensions: Some(Vec2::new(8.0, 6.0)),
    };
    let segments = [
        (Vec2::new(0.0, 2.5), Vec2::new(7.0, 2.5)),
        (Vec2::new(3.5, 0.0), Vec2::new(3.5, 5.0)),
        (Vec2::new(1.0, 1.0), Vec2::new(1.25, 1.25)),
        (Vec2::new(2.0, 2.0), Vec2::new(1.75, 1.75)),
        (Vec2::ZERO, Vec2::ZERO),
    ];
    let (g, stats) = compact_trace(grid(p), &segments, p.content);
    assert_eq!(stats.input, stats.clipped + stats.strips + stats.circles);
    assert!(
        g.positions
            .iter()
            .all(|a| a.iter().all(|v| v.is_finite()) && p.content.contains(Vec2::new(a[0], a[1])))
    );
    assert!(g.indices.iter().all(|i| (*i as usize) < g.positions.len()));
    let halo = PAPER.to_linear().to_f32_array();
    let dark = art::BODY_INK.to_linear().to_f32_array();
    let first_dark = g.colors.iter().position(|c| *c == dark).unwrap();
    assert!(g.colors[..first_dark].iter().all(|c| *c == halo));
    assert!(g.colors[first_dark..].iter().all(|c| *c == dark));
    // The tip and the settled stroke are part of one pass inventory: no halo can erase their crossing.
    let crossing = p.project(Vec2::new(3.5, 2.5));
    let mut final_color = None;
    for triangle in g.indices.as_chunks::<3>().0 {
        let vertices: [Vec2; 3] = std::array::from_fn(|j| {
            let i = triangle[j] as usize;
            Vec2::new(g.positions[i][0], g.positions[i][1])
        });
        let signs = std::array::from_fn::<_, 3, _>(|i| {
            (vertices[(i + 1) % 3] - vertices[i]).perp_dot(crossing - vertices[i])
        });
        if signs.iter().all(|v| *v >= 0.0) || signs.iter().all(|v| *v <= 0.0) {
            final_color = Some(g.colors[triangle[0] as usize]);
        }
    }
    assert_eq!(final_color, Some(dark));
}
#[test]
fn fullmap_hides_standard_glyphs_keycaps_and_backgrounds_in_both_tab_states() {
    let mut app = app();
    app.add_systems(Update, crate::hud::apply_visibility.after(paint));
    let entity = app
        .world_mut()
        .spawn((crate::SceneNode::SpeedKey(0), Visibility::Inherited))
        .id();
    advance(&mut app, 0.0);
    assert_eq!(
        *app.world().get::<Visibility>(entity).unwrap(),
        Visibility::Hidden
    );
    app.world_mut()
        .resource_mut::<Preferences>()
        .controls_hidden = true;
    advance(&mut app, 0.0);
    assert_eq!(
        *app.world().get::<Visibility>(entity).unwrap(),
        Visibility::Hidden
    );
    app.world_mut()
        .resource_mut::<Preferences>()
        .controls_hidden = false;
    app.world_mut().resource_mut::<MapState>().active = false;
    advance(&mut app, 0.0);
    assert_eq!(
        *app.world().get::<Visibility>(entity).unwrap(),
        Visibility::Inherited
    );
}

#[cfg(feature = "map-layers")]
#[test]
fn active_inspect_changes_only_public_tip_until_settlement() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Inspect;
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([0, 0], [3, 0]);
    advance(&mut app, 0.0);
    let settled = app.world().resource::<Layers>().settled_rebuilds;
    let tip = app.world().resource::<Layers>().tip_rebuilds;
    let key = app.world().resource::<Layers>().settled_key;
    app.world_mut().resource_mut::<Motion>().tick(
        0.0,
        &[Direction::Up],
        [false; 4],
        true,
        false,
        Vec2::new(960.0, 640.0),
    );
    for _ in 0..2 {
        app.world_mut().resource_mut::<Motion>().tick(
            crate::motion::STEP_SECONDS * 0.25,
            &[],
            [false; 4],
            true,
            false,
            Vec2::new(960.0, 640.0),
        );
        advance(&mut app, 0.0);
        let layers = app.world().resource::<Layers>();
        assert_eq!(layers.settled_rebuilds, settled);
        assert!(layers.settled_key == key);
        assert!(layers.tip_rebuilds > tip);
        assert_eq!(layers.tip_key.unwrap().tip, layers.ink_key.unwrap().tip);
    }
    app.world_mut().resource_mut::<Motion>().tick(
        crate::motion::STEP_SECONDS,
        &[],
        [false; 4],
        true,
        false,
        Vec2::new(960.0, 640.0),
    );
    advance(&mut app, 0.0);
    let layers = app.world().resource::<Layers>();
    assert_eq!(layers.settled_rebuilds, settled + 1);
    assert!(layers.tip_key.unwrap().tip.is_none());
    for index in [TIP_HALO, TIP_INK] {
        assert_eq!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&layers.meshes[index])
                .unwrap()
                .count_vertices(),
            4
        );
    }
    let mut nodes = app.world_mut().query::<(&FullNode, &Transform)>();
    let mut depths = [0.0; 5];
    for (node, t) in nodes.iter(app.world()) {
        let index = match node {
            FullNode::SettledHalo => 0,
            FullNode::TipHalo => 1,
            FullNode::Ink => 2,
            FullNode::TipInk => 3,
            FullNode::Dynamic => 4,
            _ => continue,
        };
        depths[index] = t.translation.z;
    }
    assert!(depths.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn map_mesh_layout_keeps_positions_colors_indices_and_omits_only_unused_attributes() {
    let mut geometry = Geometry::default();
    geometry.square(Vec2::ZERO, 10.0, PAPER);
    let mesh = geometry.mesh();
    assert_eq!(mesh.count_vertices(), 4);
    assert_eq!(mesh.indices().unwrap().len(), 6);
    assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some());
    assert_eq!(
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_none(),
        cfg!(feature = "map-layers")
    );
    assert_eq!(
        mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_none(),
        cfg!(feature = "map-layers")
    );
}

#[test]
fn dynamic_cache_tracks_public_markers_and_crosshair_visibility_but_not_ink() {
    let mut app = app();
    let original = app.world().resource::<Layers>().dynamic_key;
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Layers>().dynamic_key == original);
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([0, 0], [1, 0]);
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Layers>().dynamic_key == original);
    app.world_mut()
        .resource_mut::<Preferences>()
        .controls_hidden = true;
    advance(&mut app, 0.0);
    let hidden = app.world().resource::<Layers>().dynamic_key.unwrap();
    assert!(!hidden.crosshair);
    assert!(
        Some(DynamicKey {
            crosshair: true,
            ..hidden
        }) == original
    );
    app.world_mut().resource_mut::<Mission>().target = [3, 0];
    advance(&mut app, 0.0);
    assert_eq!(
        app.world().resource::<Layers>().dynamic_key.unwrap().target,
        Some([3, 0])
    );
    app.world_mut().resource_mut::<Motion>().tick(
        0.0,
        &[Direction::Right],
        [false; 4],
        true,
        false,
        Vec2::new(960.0, 640.0),
    );
    app.world_mut().resource_mut::<Motion>().tick(
        crate::motion::STEP_SECONDS * 0.25,
        &[],
        [false; 4],
        true,
        false,
        Vec2::new(960.0, 640.0),
    );
    advance(&mut app, 0.0);
    let key = app.world().resource::<Layers>().dynamic_key.unwrap();
    assert_eq!(key.player, public_player(app.world().resource::<Motion>()));
    assert!(Some(key) != original);
}

#[test]
fn none_private_work_does_not_change_public_projection_or_ink_key_then_commits_together() {
    use crate::tests::{finish_recording, start_recording, tap};
    for mode in [Mode::Journey, Mode::Level(0)] {
        let mut app = app();
        enter_mode(&mut app, mode);
        app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
        start_recording(&mut app);
        app.world_mut().resource_mut::<Motion>().add_speed(2);
        tap(&mut app, &[KeyCode::KeyG]);
        app.world_mut().resource_mut::<Motion>().add_speed(998);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyH]);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyL]);
        let revision = app.world().resource::<Motion>().ink.revision();
        let rebuilds = app.world().resource::<Layers>().ink_rebuilds;
        let public_rulers = rulers(&mut app);
        #[cfg(all(feature = "perf", feature = "map-layers"))]
        assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
        finish_recording(&mut app);
        assert!(app.world().resource::<Motion>().replaying());
        assert_eq!(
            app.world().resource::<Motion>().exact_position(),
            Position::whole([0, 0])
        );
        assert_eq!(app.world().resource::<Layers>().ink_rebuilds, rebuilds);
        for _ in 0..30 {
            advance(&mut app, 0.0);
            let m = app.world().resource::<Motion>();
            let key = app.world().resource::<Layers>().ink_key.unwrap();
            if m.replaying() {
                assert_eq!(m.ink.revision(), revision);
                assert_eq!(key.revision, revision);
                assert_eq!(m.moves(), 0);
                assert!(key.tip.is_none());
                assert_eq!(rulers(&mut app), public_rulers);
                assert_public_ruler_frame(&mut app);
                #[cfg(all(feature = "perf", feature = "map-layers"))]
                assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
            } else {
                assert_eq!(m.moves(), 1);
                assert_eq!(m.cell, [1, 0]);
                assert_eq!(key.revision, m.ink.revision());
                assert!(key.revision > revision);
                #[cfg(all(feature = "perf", feature = "map-layers"))]
                assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
                break;
            }
        }
        assert!(
            !app.world().resource::<Motion>().replaying(),
            "bounded None work did not finish"
        );
    }
}

#[test]
#[ignore = "CPU-only integrated ECS/layer observations, not a GPU/window acceptance test"]
fn fullmap_layer_cpu_observations() {
    use std::hint::black_box;
    for (width, height, size, detail) in [
        (84, 60, Vec2::new(960.0, 640.0), false),
        (60, 84, Vec2::new(440.0, 320.0), false),
        (84, 60, Vec2::new(960.0, 640.0), true),
    ] {
        let mut app = app();
        app.world_mut().resource_mut::<smoke::Smoke>().directory =
            Some("unused-headless-observations".into());
        app.world_mut()
            .insert_resource(Levels(vec![smoke::fixture(width, height, 1024)]));
        app.world_mut()
            .resource_scope(|world, mut game: Mut<Game>| {
                world.resource_scope(|world, levels: Mut<Levels>| {
                    world.resource_scope(|world, mut motion: Mut<Motion>| {
                        game.enter(
                            Mode::Level(0),
                            &levels,
                            &mut motion,
                            &mut world.resource_mut::<Mission>(),
                        );
                        smoke::dense(&mut motion, levels.0[0].bounds);
                    });
                });
            });
        crate::tests::window_mut(&mut app)
            .resolution
            .set(size.x, size.y);
        app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Overview;
        advance(&mut app, 0.0);
        if detail {
            crate::tests::tap(&mut app, &[KeyCode::Backslash]);
            while app
                .world()
                .resource::<Layers>()
                .terrain_key
                .unwrap()
                .1
                .pitch
                < 16.0
            {
                crate::tests::tap(&mut app, &[KeyCode::Equal]);
            }
        }
        let first = *app.world().resource::<Layers>().samples.last().unwrap();
        let terrain_before = app.world().resource::<Layers>().terrain_rebuilds;
        let mut elapsed = Vec::new();
        let mut paint = Vec::new();
        let bounds = app.world().resource::<Levels>().0[0].bounds;
        for i in 0..205 {
            // Each fresh revision obliges a complete public ink replacement. No cache-hit omission.
            app.world_mut().resource_mut::<Motion>().ink.record(
                offset(bounds[0], [(i % 83) as i64, (i / 83) as i64]),
                [1, 0],
            );
            let start = std::time::Instant::now();
            advance(&mut app, 0.0);
            if i >= 5 {
                elapsed.push(black_box(start.elapsed().as_secs_f64() * 1000.0));
                paint.push(*app.world().resource::<Layers>().samples.last().unwrap());
            }
        }
        elapsed.sort_by(f64::total_cmp);
        paint.sort_by(f64::total_cmp);
        let q = |v: &[f64], p: f64| v[((v.len() as f64 * p).ceil() as usize) - 1];
        let layers = app.world().resource::<Layers>();
        let meshes = app.world().resource::<Assets<Mesh>>();
        let bytes: usize = layers
            .meshes
            .iter()
            .map(|h| {
                let m = meshes.get(h).unwrap();
                m.count_vertices() * 48 + m.indices().unwrap().len() * 4
            })
            .sum();
        println!(
            "CPU_ONLY {width}x{height} window={size:?} detail={detail} samples={} first_map_ms={first:.3} map_p95={:.3} map_p99={:.3} map_max={:.3} ecs_p95={:.3} ecs_p99={:.3} ecs_max={:.3} buffers_bytes={bytes}",
            paint.len(),
            q(&paint, 0.95),
            q(&paint, 0.99),
            q(&paint, 1.0),
            q(&elapsed, 0.95),
            q(&elapsed, 0.99),
            q(&elapsed, 1.0)
        );
        assert_eq!(
            layers.terrain_rebuilds, terrain_before,
            "dirty ink must not invalidate fixed terrain"
        );
        if width == 84 && !detail {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyL);
            let mut moving = Vec::new();
            for _ in 0..2000 {
                let prior = app.world().resource::<Layers>().ink_rebuilds;
                advance(&mut app, 0.005);
                let layers = app.world().resource::<Layers>();
                if layers.ink_rebuilds > prior && layers.ink_key.unwrap().tip.is_some() {
                    moving.push(*layers.samples.last().unwrap());
                    if moving.len() == 200 {
                        break;
                    }
                }
            }
            assert_eq!(moving.len(), 200);
            moving.sort_by(f64::total_cmp);
            println!(
                "CPU_ONLY active_Full_shared_tip map_p95={:.3} map_p99={:.3} max={:.3}",
                q(&moving, 0.95),
                q(&moving, 0.99),
                q(&moving, 1.0)
            );
            assert_eq!(
                app.world().resource::<Layers>().terrain_rebuilds,
                terrain_before
            );
        }
    }
}

fn enter_mode(app: &mut App, mode: Mode) {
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
    advance(app, 0.0);
}
fn mesh_positions(app: &App) -> Vec<Vec<[f32; 3]>> {
    let layers = app.world().resource::<Layers>();
    let meshes = app.world().resource::<Assets<Mesh>>();
    layers
        .meshes
        .iter()
        .map(|h| {
            let bevy::mesh::VertexAttributeValues::Float32x3(points) = meshes
                .get(h)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
            else {
                panic!("positions")
            };
            points.clone()
        })
        .collect()
}
fn mesh_colors(app: &App, layer: usize) -> Vec<[f32; 4]> {
    let layers = app.world().resource::<Layers>();
    let mesh = app
        .world()
        .resource::<Assets<Mesh>>()
        .get(&layers.meshes[layer])
        .unwrap();
    let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) =
        mesh.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("colors");
    };
    colors.clone()
}
fn rulers(app: &mut App) -> Vec<(usize, Vec3, String)> {
    let mut q = app.world_mut().query::<(&FullNode, &Transform, &Text2d)>();
    let mut result = q
        .iter(app.world())
        .filter_map(|(node, t, text)| match node {
            FullNode::Text(i) if *i >= 5 => Some((*i, t.translation, text.0.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    result.sort_by_key(|r| r.0);
    result
}
#[test]
fn tab_hides_and_restores_guides_without_changing_the_projection_or_ink() {
    for mode in [Mode::Journey, Mode::Level(0), Mode::Canvas] {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(639.0, 640.0),
            Vec2::new(640.0, 640.0),
            Vec2::new(641.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1280.0, 900.0),
        ] {
            for framing in [0, 1, 2, 3] {
                let mut app = app();
                enter_mode(&mut app, mode);
                crate::tests::window_mut(&mut app)
                    .resolution
                    .set(size.x, size.y);
                advance(&mut app, 0.0);
                app.world_mut().resource_mut::<MapState>().framing = if framing == 0 {
                    map_view::Framing::Overview
                } else {
                    map_view::Framing::Follow
                };
                advance(&mut app, 0.0);
                if framing == 2 {
                    crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
                }
                if framing == 3 {
                    for _ in 0..40 {
                        crate::tests::tap(&mut app, &[KeyCode::Minus]);
                    }
                }
                app.world_mut()
                    .resource_mut::<Motion>()
                    .ink
                    .record([0, 0], [2, 0]);
                advance(&mut app, 0.0);
                let layers = app.world().resource::<Layers>();
                let terrain_key = layers.terrain_key;
                let ink_key = layers.ink_key;
                let ink_rebuilds = layers.ink_rebuilds;
                let positions = mesh_positions(&app);
                let labels = rulers(&mut app);
                let terrain = mesh_colors(&app, 0);
                let markers = mesh_colors(&app, 2);
                let grid = [GRID, FINE_GRID].map(|c| c.to_linear().to_f32_array());
                let axis = AXIS.to_linear().to_f32_array();
                assert!(markers.contains(&axis));
                for hidden in [true, false] {
                    crate::tests::tap(&mut app, &[KeyCode::Tab]);
                    assert_eq!(
                        app.world().resource::<Preferences>().controls_hidden,
                        hidden
                    );
                    let layers = app.world().resource::<Layers>();
                    assert!(layers.terrain_key == terrain_key);
                    assert!(layers.ink_key == ink_key);
                    assert_eq!(layers.ink_rebuilds, ink_rebuilds);
                    let current = mesh_positions(&app);
                    if hidden {
                        assert_eq!(
                            mesh_colors(&app, 0),
                            terrain
                                .iter()
                                .copied()
                                .filter(|c| !grid.contains(c))
                                .collect::<Vec<_>>()
                        );
                        assert_eq!(
                            mesh_colors(&app, 2),
                            markers
                                .iter()
                                .copied()
                                .filter(|&c| c != axis)
                                .collect::<Vec<_>>()
                        );
                        for i in [1].into_iter().chain(3..positions.len()) {
                            assert_eq!(current[i], positions[i]);
                        }
                        assert!(on_screen_ruler_offsets(&mut app).iter().all(Vec::is_empty));
                    } else {
                        assert_eq!(current, positions);
                        assert_eq!(mesh_colors(&app, 0), terrain);
                        assert_eq!(mesh_colors(&app, 2), markers);
                        assert_eq!(rulers(&mut app), labels);
                        assert!(
                            on_screen_ruler_offsets(&mut app)
                                .iter()
                                .all(|axis| !axis.is_empty())
                        );
                    }
                    let mut q = app.world_mut().query::<(&FullNode, &Transform)>();
                    for (node, t) in q.iter(app.world()) {
                        if matches!(
                            node,
                            FullNode::Text(3 | 4)
                                | FullNode::FollowHint
                                | FullNode::PanHint
                                | FullNode::PanArrow(_)
                        ) {
                            assert_eq!(t.scale == Vec3::ZERO, hidden);
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn journey_terrain_and_rulers_are_local_exact_and_unbounded_by_initial_view() {
    let mut app = app();
    enter_mode(&mut app, Mode::Journey);
    for cell in [[1_i64 << 58, -(1_i64 << 59)], [i64::MAX - 5, i64::MIN + 5]] {
        app.world_mut().resource_mut::<Motion>().cell = cell;
        if app.world().resource::<MapState>().framing != map_view::Framing::Follow {
            crate::tests::tap(&mut app, &[KeyCode::Backslash]);
        } else {
            advance(&mut app, 0.0);
        }
        let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
        assert_eq!(p.origin, cell);
        assert_eq!(p.center, Vec2::ZERO);
        assert!(p.dimensions.is_none());
        let actual = terrain(
            p,
            Vec2::new(960.0, 640.0),
            app.world().resource::<Motion>().terrain(),
            GridStyle::Cells,
        );
        let reference = terrain(
            p,
            Vec2::new(960.0, 640.0),
            &Terrain::new(crate::world::DEFAULT_SEED),
            GridStyle::Cells,
        );
        assert_eq!(actual.positions, reference.positions);
        assert_eq!(actual.colors, reference.colors);
        let labels = rulers(&mut app);
        for (i, translation, label) in labels {
            let axis = usize::from(i >= 69);
            let camera = app.world().resource::<Motion>().pose(false).camera;
            let local = if axis == 0 {
                (translation.x - camera.x - p.content.center().x) / p.pitch + p.center.x
            } else {
                (translation.y - camera.y - p.content.center().y) / p.pitch + p.center.y
            };
            let tick = local.round() as i64;
            assert_eq!(
                label,
                app.world()
                    .resource::<Motion>()
                    .exact_position()
                    .offset_label(
                        offset(p.origin, if axis == 0 { [tick, 0] } else { [0, tick] }),
                        axis
                    )
                    .trim_start_matches('-')
            );
        }
        let before = p.center_point();
        crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
        let after = app.world().resource::<Layers>().terrain_key.unwrap().1;
        assert_eq!(after.center_point(), before.shifted(Vec2::X * 3.0));
        for _ in 0..100 {
            crate::tests::tap(&mut app, &[KeyCode::ArrowRight]);
        }
        let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
        assert_eq!(p.center_point(), before.shifted(Vec2::X * (101.0 * 3.0)));
        assert!(p.sample_count() <= 88 * 64);
        let terrain_ref = terrain(
            p,
            Vec2::new(960.0, 640.0),
            &Terrain::new(crate::world::DEFAULT_SEED),
            GridStyle::Cells,
        );
        let meshes = app.world().resource::<Assets<Mesh>>();
        let drawn = meshes
            .get(&app.world().resource::<Layers>().meshes[0])
            .unwrap();
        let bevy::mesh::VertexAttributeValues::Float32x4(colors) =
            drawn.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
        else {
            panic!("colors")
        };
        assert_eq!(colors, &terrain_ref.colors);
    }
}
#[test]
fn inactive_fullmap_has_no_floating_hint_in_journey_levels_hub_or_hidden_panel() {
    let mut app = app();
    for mode in [Mode::Journey, Mode::Level(0), Mode::Hub] {
        enter_mode(&mut app, mode);
        app.world_mut().resource_mut::<MapState>().active = false;
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(639.0, 640.0),
            Vec2::new(640.0, 640.0),
            Vec2::new(641.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(1280.0, 900.0),
        ] {
            crate::tests::window_mut(&mut app)
                .resolution
                .set(size.x, size.y);
            app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
            advance(&mut app, 0.0);
            let mut q = app.world_mut().query::<(&FullNode, &Transform)>();
            assert!(q.iter(app.world()).all(|(_, t)| t.scale == Vec3::ZERO));
        }
    }
}

#[test]
fn journey_half_endpoint_follow_and_ink_use_actual_large_origin_not_a_new_spawn() {
    let mut app = app();
    enter_mode(&mut app, Mode::Journey);
    let cell = [(1_i64 << 59) + 7, -(1_i64 << 58) + 11];
    let mut motion = Motion::new(Terrain::empty());
    motion.cell = cell;
    app.world_mut().insert_resource(motion);
    app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
    crate::tests::tap(&mut app, &[KeyCode::KeyF]);
    crate::tests::tap(&mut app, &[KeyCode::KeyL]);
    let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
    assert_eq!(p.origin, cell);
    assert_eq!(p.center, Vec2::new(0.5, 0.0));
    assert_eq!(
        public_player(app.world().resource::<Motion>()),
        MapPoint::new(cell, Vec2::new(0.5, 0.0))
    );
    let [a, b] = p.visible();
    let segments = app.world().resource::<Motion>().ink.segments(
        p.origin,
        [a[0] as i32, b[0] as i32, a[1] as i32, b[1] as i32],
    );
    assert_eq!(segments, vec![(Vec2::ZERO, Vec2::new(0.5, 0.0))]);
    assert!(public_tip(app.world().resource::<Motion>(), p).is_none());
    let mut distant = p;
    distant.origin = [0, 0];
    let m = p.marker_point(MapPoint::new([0, 0], Vec2::ZERO));
    assert!(m.is_finite());
    distant.origin = [i64::MIN / 2, i64::MAX / 2];
    assert!(
        distant
            .marker_point(public_player(app.world().resource::<Motion>()))
            .is_finite()
    );
}

fn pan_arrow_rectangles(app: &mut App) -> Vec<(Direction, Rect)> {
    let camera = app.world().resource::<Motion>().pose(false).camera;
    let mut q = app.world_mut().query::<(&FullNode, &Mesh2d, &Transform)>();
    let meshes = app.world().resource::<Assets<Mesh>>();
    q.iter(app.world())
        .filter_map(|(node, mesh, t)| {
            let FullNode::PanArrow(direction) = node else {
                return None;
            };
            let bevy::mesh::VertexAttributeValues::Float32x3(points) = meshes
                .get(&mesh.0)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
            else {
                panic!("positions")
            };
            assert!(!points.is_empty());
            let mut min = Vec2::splat(f32::INFINITY);
            let mut max = Vec2::splat(f32::NEG_INFINITY);
            for point in points {
                let p = t.transform_point(Vec3::from_array(*point)).truncate() - camera;
                min = min.min(p);
                max = max.max(p);
            }
            Some((*direction, Rect { min, max }))
        })
        .collect()
}
#[test]
fn ascii_footer_and_drawn_arrows_fit_without_overlap() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        for following in [false, true] {
            for size in [
                Vec2::new(440.0, 320.0),
                Vec2::new(639.0, 640.0),
                Vec2::new(640.0, 640.0),
                Vec2::new(641.0, 640.0),
                Vec2::new(960.0, 640.0),
                Vec2::new(1280.0, 900.0),
            ] {
                let mut app = app();
                enter_mode(&mut app, mode);
                crate::tests::window_mut(&mut app)
                    .resolution
                    .set(size.x, size.y);
                {
                    let mut m = app.world_mut().resource_mut::<Motion>();
                    m.cell = [(1_i64 << 58) + 7, -(1_i64 << 59)];
                    m.add_speed(998);
                    m.subtract_half();
                    m.hold_input(true, true);
                    m.tick(0.0, &[], [false; 4], true, true, size);
                    m.cycle_input(true, false, Vec::new());
                    m.tick(0.0, &[], [false; 4], true, true, size);
                }
                advance(&mut app, 0.0);
                if !following {
                    crate::tests::tap(&mut app, &[KeyCode::Backslash]);
                }
                let camera = app.world().resource::<Motion>().pose(false).camera;
                let footer = crate::map_view::footer_layout(size);
                let mut q = app
                    .world_mut()
                    .query::<(&FullNode, &Text2d, &TextFont, &Anchor, &Transform)>();
                let mut rectangles = Vec::new();
                for (node, text, font, anchor, t) in q.iter(app.world()) {
                    let point = match node {
                        FullNode::Text(3) => footer.navigation,
                        FullNode::Text(4) => footer.exit,
                        FullNode::PanHint => footer.pan,
                        FullNode::FollowHint => footer.follow,
                        _ => continue,
                    };
                    assert!(text.is_ascii());
                    assert!(!text.contains('·') && !text.contains('\u{fffd}'));
                    assert!(!text.contains("arrows pan") && !text.contains("\\ /"));
                    let FontSize::Px(px) = font.font_size else {
                        panic!("font")
                    };
                    let width = text.chars().count() as f32 * px * 0.65 * t.scale.x;
                    let height = px * 1.3 * t.scale.y;
                    assert_eq!(t.translation.truncate() - camera, point);
                    let right = *anchor == Anchor::CENTER_RIGHT;
                    let rectangle = Rect::from_corners(
                        Vec2::new(
                            if right { point.x - width } else { point.x },
                            point.y - height * 0.5,
                        ),
                        Vec2::new(
                            if right { point.x } else { point.x + width },
                            point.y + height * 0.5,
                        ),
                    );
                    match node {
                        FullNode::Text(3) => assert_eq!(text.0, "- / + zoom"),
                        FullNode::PanHint => assert_eq!(text.0, "/ pan"),
                        FullNode::FollowHint => assert_eq!(
                            text.0,
                            if following {
                                "unfollow  \\"
                            } else {
                                "  follow  \\"
                            }
                        ),
                        FullNode::Text(4) => {
                            assert!(right);
                            assert_eq!(point, Vec2::new(size.x * 0.5 - 20.0, -size.y * 0.5 + 20.0));
                            assert_eq!(text.0, "esc / return to minimap");
                        }
                        _ => unreachable!(),
                    }
                    rectangles.push((rectangle, right));
                }
                assert_eq!(rectangles.len(), 4);
                let arrows = pan_arrow_rectangles(&mut app);
                assert_eq!(arrows.len(), 4);
                rectangles.extend(arrows.into_iter().map(|(_, r)| (r, false)));
                for (i, (a, is_return)) in rectangles.iter().enumerate() {
                    assert!(a.min.x >= -size.x * 0.5 && a.max.x <= size.x * 0.5);
                    assert!(
                        a.min.y >= -size.y * 0.5
                            && a.max.y < -size.y * 0.5 + footer.reserved_height
                    );
                    for (b, other_return) in &rectangles[i + 1..] {
                        let overlap = a.intersect(*b).size();
                        assert!(
                            overlap.x <= 0.0 || overlap.y <= 0.0,
                            "footer overlaps {a:?} / {b:?}"
                        );
                        if size.x >= 640.0 && (*is_return || *other_return) {
                            let gap = a.min.x.max(b.min.x) - a.max.x.min(b.max.x);
                            assert!(gap >= 20.0, "return gap {gap}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn fullmap_state_line_is_absent_in_live_half_recording_and_playback_states() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        for state in 0..4 {
            let mut app = app();
            enter_mode(&mut app, mode);
            match state {
                1 => {
                    app.world_mut().resource_mut::<Motion>().subtract_half();
                }
                2 => {
                    crate::tests::start_recording(&mut app);
                    crate::tests::tap(&mut app, &[KeyCode::KeyF, KeyCode::KeyG]);
                }
                3 => {
                    crate::tests::start_recording(&mut app);
                    crate::tests::tap(&mut app, &[KeyCode::KeyL]);
                    crate::tests::finish_recording(&mut app);
                    assert!(app.world().resource::<Motion>().replaying());
                }
                _ => {}
            }
            advance(&mut app, 0.0);
            let mut q = app.world_mut().query::<(&FullNode, &Text2d)>();
            let mut footer = 0;
            let mut rulers = 0;
            for (node, text) in q.iter(app.world()) {
                if let FullNode::Text(i) = node {
                    assert!(*i >= 3, "removed status/header node {i} was spawned");
                    assert!(
                        !text.starts_with("distance ")
                            && !text.contains("cycles ")
                            && !text.contains("(full)")
                            && !text.contains("(half)")
                    );
                    if *i <= 4 {
                        footer += 1;
                    } else {
                        rulers += 1;
                    }
                }
            }
            assert_eq!(footer, 2);
            assert_eq!(rulers, 128);
            let mut q = app.world_mut().query::<&FullNode>();
            assert_eq!(
                q.iter(app.world())
                    .filter(|n| matches!(n, FullNode::FollowHint))
                    .count(),
                1
            );
        }
    }
}

#[test]
fn backslash_follows_large_animated_half_endpoint_then_freezes_without_finishing_motion() {
    let mut app = app();
    enter_mode(&mut app, Mode::Journey);
    app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Inspect;
    let mut motion = Motion::new(Terrain::empty());
    motion.cell = [1_i64 << 59, -(1_i64 << 58)];
    app.world_mut().insert_resource(motion);
    crate::tests::tap(&mut app, &[KeyCode::KeyF]);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyL);
    advance(&mut app, 0.0);
    advance(&mut app, 0.09);
    assert!(
        app.world()
            .resource::<Motion>()
            .trace_tip(app.world().resource::<Motion>().cell)
            .is_some()
    );
    let endpoint = public_player(app.world().resource::<Motion>());
    let pitch = app
        .world()
        .resource::<Layers>()
        .terrain_key
        .unwrap()
        .1
        .pitch;
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Backslash);
    advance(&mut app, 0.0);
    let followed = app.world().resource::<Layers>().terrain_key.unwrap().1;
    assert_eq!(followed.pitch, pitch);
    assert_eq!(followed.center_point(), endpoint);
    assert!(app.world().resource::<Motion>().moving());
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Backslash);
    advance(&mut app, 0.0);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Backslash);
    advance(&mut app, 0.0);
    assert_eq!(
        app.world().resource::<MapState>().framing,
        crate::map_view::Framing::Inspect
    );
    advance(&mut app, 0.02);
    assert_eq!(
        app.world().resource::<Layers>().terrain_key.unwrap().1,
        followed
    );
    assert_ne!(public_player(app.world().resource::<Motion>()), endpoint);
}

#[test]
fn four_pan_arrow_nodes_reuse_one_ink_mesh_and_keep_rotation_scale_and_visibility() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        let mut app = app();
        enter_mode(&mut app, mode);
        let size = Vec2::new(960.0, 640.0);
        let footer = crate::map_view::footer_layout(size);
        let mut first_mesh = None;
        let mut first_material = None;
        for hidden in [false, true, false] {
            app.world_mut()
                .resource_mut::<Preferences>()
                .controls_hidden = hidden;
            advance(&mut app, 0.0);
            let camera = app.world().resource::<Motion>().pose(false).camera;
            let mut q = app.world_mut().query::<(
                &FullNode,
                &Mesh2d,
                &MeshMaterial2d<ColorMaterial>,
                &Transform,
            )>();
            let mut seen = [false; 4];
            for (node, mesh, material, t) in q.iter(app.world()) {
                let FullNode::PanArrow(direction) = node else {
                    continue;
                };
                seen[direction.index()] = true;
                assert_eq!(
                    t.translation.truncate() - camera,
                    footer.arrows[direction.index()]
                );
                assert_eq!(t.translation.z, 123.0);
                assert_eq!(
                    t.scale,
                    if hidden {
                        Vec3::ZERO
                    } else {
                        Vec3::splat(PAN_ARROW_SCALE)
                    }
                );
                assert!((t.rotation * Vec3::X - direction.delta().extend(0.0)).length() < 0.00001);
                assert_eq!(*first_mesh.get_or_insert(mesh.0.id()), mesh.0.id());
                assert_eq!(
                    *first_material.get_or_insert(material.0.id()),
                    material.0.id()
                );
                let meshes = app.world().resource::<Assets<Mesh>>();
                let m = meshes.get(&mesh.0).unwrap();
                assert!(m.count_vertices() > 0 && !m.indices().unwrap().is_empty());
                assert_eq!(
                    app.world()
                        .resource::<Assets<ColorMaterial>>()
                        .get(&material.0)
                        .unwrap()
                        .color,
                    INK
                );
                assert!(
                    app.world()
                        .resource::<Layers>()
                        .meshes
                        .iter()
                        .all(|h| h.id() != mesh.0.id())
                );
            }
            assert_eq!(seen, [true; 4]);
            assert_eq!(
                app.world().resource::<Assets<Mesh>>().len(),
                if cfg!(feature = "map-layers") { 8 } else { 5 }
            );
        }
        app.world_mut().resource_mut::<MapState>().active = false;
        advance(&mut app, 0.0);
        let mut q = app.world_mut().query::<(&FullNode, &Transform)>();
        assert!(
            q.iter(app.world())
                .filter(|(n, _)| matches!(
                    n,
                    FullNode::PanArrow(_) | FullNode::PanHint | FullNode::FollowHint
                ))
                .all(|(_, t)| t.scale == Vec3::ZERO)
        );
        enter_mode(&mut app, Mode::Hub);
        let mut q = app.world_mut().query::<(&FullNode, &Transform)>();
        assert!(q.iter(app.world()).all(|(_, t)| t.scale == Vec3::ZERO));
    }
}

#[test]
fn widest_journey_stop_builds_terrain_and_ink_at_the_sampling_limit() {
    let p = Projection {
        content: Rect::from_center_size(Vec2::ZERO, Vec2::new(904.0, 600.0)),
        origin: [-(1_i64 << 59), 1_i64 << 58],
        center: Vec2::new(0.375, 0.625),
        pitch: 4.0,
        dimensions: None,
    };
    let [low, high] = p.visible();
    assert_eq!([high[0] - low[0] + 1, high[1] - low[1] + 1], [230, 154]);
    assert_eq!(p.sample_count(), 230 * 154);
    let floor = terrain(
        p,
        Vec2::new(960.0, 800.0),
        &Terrain::new(crate::world::DEFAULT_SEED),
        GridStyle::Hidden,
    );
    let mut visible_tiles = 0;
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            let center = Vec2::new(x as f32, y as f32);
            let tile = Rect::from_corners(
                p.project(center - Vec2::splat(0.5)),
                p.project(center + Vec2::splat(0.5)),
            );
            if tile.intersect(p.content).size().min_element() > 0.0 {
                visible_tiles += 1;
            }
        }
    }
    // Neighbor/alignment samples outside the content clip must emit no terrain.
    assert_eq!(floor.positions.len(), (visible_tiles + 1) * 4);
    let mut paths = crate::ink::Paths::default();
    paths.record(offset(p.origin, [-4, 0]), [8, 0]);
    paths.record(offset(p.origin, [0, -4]), [0, 8]);
    for half in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        paths.record_exact(
            Position {
                cell: offset(p.origin, [-2, -2]),
                half,
            },
            [2, 0],
            0.25,
        );
        paths.record_exact(
            Position {
                cell: offset(p.origin, [-1, -2]),
                half,
            },
            [-2, 0],
            0.25,
        );
        paths.record_exact(
            Position {
                cell: p.origin,
                half,
            },
            [2, 2],
            0.5,
        );
    }
    let mut trace = paths.segments(
        p.origin,
        [low[0] as i32, high[0] as i32, low[1] as i32, high[1] as i32],
    );
    for phase in [
        Vec2::ZERO,
        Vec2::new(0.5, 0.0),
        Vec2::new(0.0, 0.5),
        Vec2::splat(0.5),
    ] {
        assert!(trace.contains(&(
            Vec2::new(-2.0, -2.0) + phase,
            Vec2::new(-1.75, -2.0) + phase
        )));
        assert!(trace.contains(&(
            Vec2::new(-1.25, -2.0) + phase,
            Vec2::new(-1.0, -2.0) + phase
        )));
    }
    trace.push((
        Vec2::new(low[0] as f32, low[1] as f32),
        Vec2::new(high[0] as f32, high[1] as f32),
    ));
    let (ink, stats) = compact_trace_sampled(grid(p), &trace, p.content, p.sample_count());
    assert_eq!(stats.input, stats.clipped + stats.strips + stats.circles);
    assert!(
        ink.positions
            .iter()
            .all(|a| a.iter().all(|v| v.is_finite()) && p.content.contains(Vec2::new(a[0], a[1])))
    );
    assert!(
        ink.indices
            .iter()
            .all(|i| (*i as usize) < ink.positions.len())
    );
    let dark = art::BODY_INK.to_linear().to_f32_array();
    let first = ink.colors.iter().position(|c| *c == dark).unwrap();
    assert!(
        ink.colors[..first]
            .iter()
            .all(|c| *c == PAPER.to_linear().to_f32_array())
    );
    assert!(ink.colors[first..].iter().all(|c| *c == dark));
}

fn ruler_offset_at(p: Projection, player: MapPoint, screen: Vec2, axis: usize) -> i64 {
    // Recover the tick in local screen coordinates before adding world offsets.
    // A distant crosshair can be outside the range of exact f32 integers.
    let tick = ((screen[axis] - p.content.center()[axis]) / p.pitch + p.center[axis]
        - player.fraction[axis])
        .round() as i64;
    p.origin[axis]
        .wrapping_add(tick)
        .wrapping_sub(player.cell[axis])
}

fn assert_public_ruler_frame(app: &mut App) {
    let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
    let motion = app.world().resource::<Motion>();
    let player = public_player(motion);
    let camera = motion
        .pose(app.world().resource::<Preferences>().motion.reduced())
        .camera;
    let cross = p.project(player.relative(p.origin));
    let dynamic_geometry = dynamic(
        p,
        motion,
        Some(app.world().resource::<Mission>().target),
        false,
        true,
        None,
    );
    let axis_color = AXIS.to_linear().to_f32_array();
    let axis_points = dynamic_geometry
        .positions
        .iter()
        .zip(&dynamic_geometry.colors)
        .filter(|(_, c)| **c == axis_color)
        .map(|(v, _)| Vec2::new(v[0], v[1]))
        .collect::<Vec<_>>();
    let mut nodes = app
        .world_mut()
        .query::<(&FullNode, &Transform, &Text2d, &Anchor)>();
    let mut values: [Vec<(i64, Vec2)>; 2] = default();
    for (node, t, text, anchor) in nodes.iter(app.world()) {
        if let FullNode::Text(i @ 5..=132) = node {
            let axis = usize::from(*i >= 69);
            assert_eq!(
                *anchor,
                if axis == 0 {
                    Anchor::CENTER
                } else {
                    Anchor::CENTER_RIGHT
                }
            );
            if t.scale == Vec3::ZERO {
                continue;
            }
            let screen = t.translation.truncate() - camera;
            let value = ruler_offset_at(p, player, screen, axis);
            assert_eq!(text.0, value.unsigned_abs().to_string());
            if axis == 0 {
                assert!((screen.y - (p.content.max.y + RULER_TOP_INSET)).abs() < 0.001);
            } else {
                let right = p.content.min.x - ruler_side_inset(RULER_TOP_INSET, FULLMAP_FONT_SIZE);
                assert!((screen.x - right).abs() < 0.001);
            }
            values[axis].push((value, screen));
            let tick = player.cell[axis]
                .wrapping_sub(p.origin[axis])
                .wrapping_add(value);
            let expected = p.content.center()[axis]
                + (tick as f32 + player.fraction[axis] - p.center[axis]) * p.pitch;
            assert!((screen[axis] - expected).abs() < 0.001);
        }
    }
    let scene = scene(
        app.world().resource::<Game>(),
        app.world().resource::<Levels>(),
    );
    let stride = map_view::ruler_stride(p, scene);
    for axis in 0..2 {
        assert!(values[axis].len() <= 64);
        for (v, _) in &values[axis] {
            assert_eq!(v.rem_euclid(stride), 0);
        }
        for pair in values[axis].windows(2) {
            assert_eq!(pair[1].0.wrapping_sub(pair[0].0), stride);
            assert!((pair[1].1[axis] - pair[0].1[axis] - stride as f32 * p.pitch).abs() < 0.001);
        }
        let safe = if axis == 0 {
            (p.content.min.x + 8.0)..=(p.content.max.x - 18.0)
        } else {
            (p.content.min.y + 6.0)..=(p.content.max.y - 6.0)
        };
        let zeros = values[axis]
            .iter()
            .filter(|(v, _)| *v == 0)
            .collect::<Vec<_>>();
        assert_eq!(zeros.len(), usize::from(safe.contains(&cross[axis])));
        if let Some((_, point)) = zeros.first() {
            let line = axis_points
                .as_chunks::<4>()
                .0
                .iter()
                .find(|v| {
                    v.iter().map(|q| q[axis]).fold(f32::NEG_INFINITY, f32::max)
                        - v.iter().map(|q| q[axis]).fold(f32::INFINITY, f32::min)
                        < 0.801
                })
                .unwrap();
            let center = line.iter().map(|q| q[axis]).sum::<f32>() / 4.0;
            assert!(
                (point[axis] - center).abs() < 0.001,
                "zero label must center on drawn crosshair"
            );
        }
    }
}

fn half_position_motion(cell: Cell) -> Motion {
    let floor = (-3..=3).flat_map(|x| (-3..=3).map(move |y| offset(cell, [x, y])));
    let mut m = Motion::new(Terrain::fixed(floor));
    m.cell = cell;
    for direction in [Direction::Right, Direction::Up] {
        m.subtract_half();
        m.tick(
            0.0,
            &[direction],
            [false; 4],
            true,
            true,
            Vec2::new(960.0, 640.0),
        );
        m.tick(0.2, &[], [false; 4], true, true, Vec2::new(960.0, 640.0));
    }
    assert_eq!(public_player(&m).fraction, Vec2::splat(0.5));
    m
}

#[test]
fn public_crosshair_rulers_keep_zero_and_stride_at_all_navigable_zoom_stops_and_origins() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        for cell in [
            [-11, -15],
            [1_i64 << 58, -(1_i64 << 59)],
            [i64::MAX - 100, i64::MIN + 100],
        ] {
            for framing in [
                map_view::Framing::Overview,
                map_view::Framing::Follow,
                map_view::Framing::Inspect,
            ] {
                let mut app = app();
                enter_mode(&mut app, mode);
                if matches!(mode, Mode::Level(_)) {
                    app.world_mut().resource_mut::<Levels>().0[0].bounds =
                        [offset(cell, [-41, -29]), offset(cell, [42, 30])];
                } else {
                    app.world_mut().resource_mut::<Game>().revision += 1;
                }
                app.world_mut().insert_resource(half_position_motion(cell));
                advance(&mut app, 0.0);
                app.world_mut().resource_mut::<MapState>().framing = framing;
                advance(&mut app, 0.0);
                assert_public_ruler_frame(&mut app);
                for _ in 0..12 {
                    crate::tests::tap(&mut app, &[KeyCode::Equal]);
                    assert_public_ruler_frame(&mut app);
                }
                for _ in 0..20 {
                    crate::tests::tap(&mut app, &[KeyCode::Minus]);
                    assert_public_ruler_frame(&mut app);
                }
            }
        }
    }
}

#[test]
fn inflight_follow_ruler_zero_uses_public_fraction_not_settled_position() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        let mut app = app();
        enter_mode(&mut app, mode);
        let cell = app.world().resource::<Motion>().cell;
        let mut m = half_position_motion(cell);
        m.tick(
            0.0,
            &[Direction::Right],
            [false; 4],
            true,
            false,
            Vec2::new(960.0, 640.0),
        );
        app.world_mut().insert_resource(m);
        app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Follow;
        for _ in 0..12 {
            app.world_mut().resource_mut::<Motion>().tick(
                0.01,
                &[],
                [false; 4],
                true,
                false,
                Vec2::new(960.0, 640.0),
            );
            advance(&mut app, 0.0);
            let motion = app.world().resource::<Motion>();
            assert_ne!(
                public_player(motion).fraction,
                motion.exact_position().fraction()
            );
            assert_public_ruler_frame(&mut app);
        }
    }
}

#[test]
fn inspect_crosshair_axes_stay_independent_when_only_one_player_axis_is_visible() {
    for distant_axis in 0..2 {
        let mut app = app();
        enter_mode(&mut app, Mode::Journey);
        let cell = [i64::MAX, i64::MIN];
        app.world_mut().insert_resource(half_position_motion(cell));
        crate::tests::tap(&mut app, &[KeyCode::Backslash]);
        assert_public_ruler_frame(&mut app);
        {
            let mut m = app.world_mut().resource_mut::<Motion>();
            m.cell[distant_axis] = m.cell[distant_axis].wrapping_add(1_i64 << 55);
            m.cell[1 - distant_axis] = m.cell[1 - distant_axis].wrapping_add(1);
        }
        advance(&mut app, 0.0);
        assert_public_ruler_frame(&mut app);
        let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
        let g = dynamic(
            p,
            app.world().resource::<Motion>(),
            Some([0, 0]),
            false,
            true,
            None,
        );
        assert_eq!(
            g.colors
                .iter()
                .filter(|c| **c == AXIS.to_linear().to_f32_array())
                .count(),
            4
        );
    }
}

#[test]
fn horizontal_ruler_centers_one_two_and_three_digit_offsets_and_omits_offscreen_zero() {
    let mut app = app();
    enter_mode(&mut app, Mode::Journey);
    let cell = [-3, -7];
    app.world_mut().insert_resource(half_position_motion(cell));
    crate::tests::tap(&mut app, &[KeyCode::Backslash]);
    let mut seen = std::collections::HashSet::new();
    for delta in [0, 150] {
        app.world_mut().resource_mut::<Motion>().cell[0] = cell[0] - delta;
        advance(&mut app, 0.0);
        assert_public_ruler_frame(&mut app);
        let mut q = app
            .world_mut()
            .query::<(&FullNode, &Text2d, &Transform, &Anchor)>();
        for (node, text, t, anchor) in q.iter(app.world()) {
            if matches!(node, FullNode::Text(5..=68)) && t.scale != Vec3::ZERO {
                assert_eq!(*anchor, Anchor::CENTER);
                seen.insert(text.0.len());
                if delta == 150 {
                    assert_ne!(text.0, "0");
                }
            }
        }
    }
    assert!(seen.is_superset(&[1, 2, 3].into_iter().collect()));
}

fn on_screen_ruler_offsets(app: &mut App) -> [Vec<i64>; 2] {
    let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
    let motion = app.world().resource::<Motion>();
    let camera = motion
        .pose(app.world().resource::<Preferences>().motion.reduced())
        .camera;
    let player = public_player(motion);
    let mut ticks: [Vec<i64>; 2] = default();
    let mut query = app.world_mut().query::<(&FullNode, &Text2d, &Transform)>();
    for (node, label, transform) in query.iter(app.world()) {
        if let FullNode::Text(i) = *node
            && i >= FIRST_RULER
            && transform.scale != Vec3::ZERO
        {
            let axis = ruler_slot(i).0;
            let offset =
                ruler_offset_at(p, player, transform.translation.truncate() - camera, axis);
            assert_eq!(label.0, offset.unsigned_abs().to_string());
            ticks[axis].push(offset);
        }
    }
    for axis in &mut ticks {
        axis.sort_unstable();
    }
    ticks
}

#[test]
fn canvas_zoom_uses_the_same_readable_grid_and_ruler_stops_across_window_sizes() {
    let mut app = app();
    enter_mode(&mut app, Mode::Canvas);
    let pitch = |app: &App| {
        app.world()
            .resource::<Layers>()
            .terrain_key
            .unwrap()
            .1
            .pitch
    };
    let set_size = |app: &mut App, (w, h)| {
        crate::tests::window_mut(app).resolution.set(w, h);
        advance(app, 0.0);
        advance(app, 0.0); // Newly admitted ruler nodes are spawned deferred.
    };
    for size in [
        (640.0, 480.0),
        (960.0, 640.0),
        (1728.0, 1084.0),
        (3840.0, 2160.0),
        (2160.0, 3840.0),
    ] {
        set_size(&mut app, size);
        assert_eq!(pitch(&app), 16.0);
        for (key, expected_pitch, stride) in [
            (KeyCode::Minus, 9.0, 5),
            (KeyCode::Minus, 4.0, 10),
            (KeyCode::Minus, 4.0, 10),
            (KeyCode::Equal, 9.0, 5),
            (KeyCode::Equal, 16.0, 3),
        ] {
            crate::tests::tap(&mut app, &[key]);
            advance(&mut app, 0.0);
            assert_eq!(pitch(&app), expected_pitch);
            for (axis, ticks) in on_screen_ruler_offsets(&mut app).into_iter().enumerate() {
                assert!(ticks.contains(&0));
                assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == stride));
                if expected_pitch == 4.0 && (if axis == 0 { size.0 } else { size.1 }) == 3840.0 {
                    assert!(ticks.len() > BASE_RULER_SLOTS);
                    assert!(*ticks.first().unwrap() < -425 && *ticks.last().unwrap() > 425);
                }
            }
            let grid = mesh_colors(&app, 0);
            assert!(grid.contains(&GRID.to_linear().to_f32_array()));
            assert_eq!(
                grid.contains(&FINE_GRID.to_linear().to_f32_array()),
                stride == 10
            );
        }
    }
    crate::tests::tap(&mut app, &[KeyCode::Minus]);
    crate::tests::tap(&mut app, &[KeyCode::Minus]);
    set_size(&mut app, (440.0, 320.0));
    assert_eq!(pitch(&app), 4.0);
    set_size(&mut app, (3840.0, 2160.0));
    assert_eq!(pitch(&app), 4.0);
}

#[test]
fn fullmap_ruler_intervals_follow_the_five_zoom_stops() {
    for mode in [Mode::Journey, Mode::Level(0), Mode::Canvas] {
        let mut app = app();
        enter_mode(&mut app, mode);
        if matches!(mode, Mode::Level(_)) {
            let cell = app.world().resource::<Motion>().cell;
            app.world_mut().resource_mut::<Levels>().0[0].bounds =
                [offset(cell, [-41, -29]), offset(cell, [42, 30])];
            advance(&mut app, 0.0);
        }
        for _ in 0..6 {
            crate::tests::tap(&mut app, &[KeyCode::Equal]);
        }
        for (key, expected) in [
            (None, 1),
            (Some(KeyCode::Minus), 2),
            (Some(KeyCode::Minus), 3),
            (Some(KeyCode::Minus), 5),
            (Some(KeyCode::Minus), 10),
            (Some(KeyCode::Minus), 10),
            (Some(KeyCode::Equal), 5),
            (Some(KeyCode::Equal), 3),
            (Some(KeyCode::Equal), 2),
            (Some(KeyCode::Equal), 1),
        ] {
            if let Some(key) = key {
                crate::tests::tap(&mut app, &[key]);
            }
            for values in on_screen_ruler_offsets(&mut app) {
                assert!(values.len() > 2);
                assert!(values.windows(2).all(|pair| pair[1] - pair[0] == expected));
            }
        }
    }
}

fn hold_map_key(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    advance(app, 0.0);
    for _ in 0..11 {
        advance(app, 0.1);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(key);
    advance(app, 0.0);
}

#[test]
fn plus_hold_enters_follow_and_reentry_preserves_zoom_but_resumes_follow() {
    for mode in [Mode::Journey, Mode::Level(0)] {
        let mut app = app();
        app.world_mut().resource_mut::<Levels>().0 = vec![smoke::fixture(84, 60, 1024)];
        enter_mode(&mut app, mode);
        let mut m = Motion::new(Terrain::empty());
        m.cell = [41, 29];
        app.world_mut().insert_resource(m);
        app.world_mut().resource_mut::<MapState>().active = false;
        app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
        advance(&mut app, 0.0);
        hold_map_key(&mut app, KeyCode::Equal);
        assert!(app.world().resource::<MapState>().active);
        assert_eq!(
            app.world().resource::<MapState>().framing,
            map_view::Framing::Follow
        );
        assert_eq!(
            app.world().resource::<MapState>().follow_hint(),
            "unfollow  \\"
        );
        let projection = app.world().resource::<Layers>().terrain_key.unwrap().1;
        let default = projection.pitch;
        if mode == Mode::Journey {
            assert_eq!(default, 16.0);
        } else {
            assert_eq!(
                default,
                (projection.content.size() / Vec2::new(84.0, 60.0))
                    .min_element()
                    .min(80.0)
            );
        }
        for _ in 0..12 {
            crate::tests::tap(&mut app, &[KeyCode::Equal]);
        }
        app.world_mut().resource_mut::<Motion>().tick(
            0.0,
            &[Direction::Right],
            [false; 4],
            true,
            false,
            Vec2::new(960.0, 640.0),
        );
        for _ in 0..3 {
            app.world_mut().resource_mut::<Motion>().tick(
                0.02,
                &[],
                [false; 4],
                true,
                false,
                Vec2::new(960.0, 640.0),
            );
            advance(&mut app, 0.0);
            let player = public_player(app.world().resource::<Motion>());
            let p = app.world().resource::<Layers>().terrain_key.unwrap().1;
            assert!((p.center_point().relative(player.cell) - player.fraction).length() < 0.0001);
            assert_public_ruler_frame(&mut app);
        }
        crate::tests::tap(&mut app, &[KeyCode::Backslash]);
        let frozen = app.world().resource::<Layers>().terrain_key.unwrap().1;
        assert_eq!(
            app.world().resource::<MapState>().framing,
            map_view::Framing::Inspect
        );
        app.world_mut().resource_mut::<Motion>().tick(
            0.02,
            &[],
            [false; 4],
            true,
            false,
            Vec2::new(960.0, 640.0),
        );
        advance(&mut app, 0.0);
        crate::tests::tap(&mut app, &[KeyCode::Tab]);
        crate::tests::window_mut(&mut app).focused = false;
        advance(&mut app, 0.0);
        crate::tests::window_mut(&mut app).focused = true;
        advance(&mut app, 0.0);
        assert_eq!(
            app.world().resource::<MapState>().framing,
            map_view::Framing::Inspect
        );
        assert_eq!(
            app.world().resource::<Layers>().terrain_key.unwrap().1,
            frozen
        );
        for _ in 0..16 {
            crate::tests::tap(&mut app, &[KeyCode::Minus]);
        }
        let zoomed_out = app
            .world()
            .resource::<Layers>()
            .terrain_key
            .unwrap()
            .1
            .pitch;
        assert!(zoomed_out < default);
        crate::tests::tap(&mut app, &[KeyCode::Escape]);
        assert!(!app.world().resource::<MapState>().active);
        hold_map_key(&mut app, KeyCode::Equal);
        assert!(app.world().resource::<MapState>().active);
        assert_eq!(
            app.world().resource::<MapState>().framing,
            map_view::Framing::Follow
        );
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .terrain_key
                .unwrap()
                .1
                .pitch,
            zoomed_out
        );
    }
}

#[cfg(all(feature = "perf", feature = "map-layers"))]
fn assert_shadow_sample_and_fresh_meshes(app: &App, calls_before: u64, rebuilds_before: u64) {
    let layers = app.world().resource::<Layers>();
    assert_eq!(
        app.world().resource::<Layers>().settled_sampler_calls - calls_before,
        layers.settled_rebuilds - rebuilds_before,
        "every existing settled rebuild still executes exactly one sampler"
    );
    let key = layers.ink_key.unwrap();
    let p = key.projection;
    let [low, high] = p.visible();
    let trace = app.world().resource::<Motion>().ink.segments(
        p.origin,
        [low[0] as i32, high[0] as i32, low[1] as i32, high[1] as i32],
    );
    let ([halo, ink], _) = map_ink::layers(grid(p), &trace, p.content, p.sample_count());
    for (slot, fresh) in [(SETTLED_HALO, nonempty(halo)), (1, nonempty(ink))] {
        let actual = app
            .world()
            .resource::<Assets<Mesh>>()
            .get(&layers.meshes[slot])
            .unwrap();
        for (id, values) in fresh.attributes() {
            assert_eq!(
                actual.attribute(*id).unwrap().get_bytes(),
                values.get_bytes()
            );
        }
        assert_eq!(
            format!("{:?}", actual.indices()),
            format!("{:?}", fresh.indices())
        );
    }
}

#[cfg(all(feature = "perf", feature = "map-layers"))]
#[test]
fn shadow_census_keeps_sampler_calls_and_fresh_mesh_bytes_through_public_lifecycle() {
    let calls = 0;
    let mut app = app();
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    enter_mode(&mut app, Mode::Canvas);
    app.world_mut().resource_mut::<MapState>().active = true;
    app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Follow;
    advance(&mut app, 0.0);
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    for (index, cell) in [[0, 0], [-17, 13], [1_i64 << 58, -(1_i64 << 59)]]
        .into_iter()
        .enumerate()
    {
        app.world_mut().insert_resource(half_position_motion(cell));
        crate::tests::window_mut(&mut app)
            .resolution
            .set(960.0 + index as f32 * 9.0, 640.0);
        advance(&mut app, 0.0);
        assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    }
    crate::profile::reset(); // Measurement phases must not change render admission.
    advance(&mut app, 0.0);
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Inspect;
    advance(&mut app, 0.0);
    let idle_calls = app.world().resource::<Layers>().settled_sampler_calls;
    for _ in 0..3 {
        advance(&mut app, 0.0);
    }
    crate::tests::tap(&mut app, &[KeyCode::Tab]);
    assert_eq!(
        app.world().resource::<Layers>().settled_sampler_calls,
        idle_calls,
        "Inspect/Tab adds no requests"
    );
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    app.world_mut().resource_mut::<MapState>().active = false;
    advance(&mut app, 0.0);
    assert_eq!(
        app.world().resource::<Layers>().settled_sampler_calls,
        idle_calls
    );
    app.world_mut().resource_mut::<MapState>().active = true;
    advance(&mut app, 0.0);
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    // Exercise the real clear and scene lifecycle rather than changing admission.
    crate::tests::tap(&mut app, &[KeyCode::Backspace]);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Backspace);
    advance(&mut app, 0.0);
    for _ in 0..4 {
        advance(&mut app, 0.25);
    }
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
    enter_mode(&mut app, Mode::Journey);
    app.world_mut().resource_mut::<MapState>().active = true;
    advance(&mut app, 0.0);
    assert_shadow_sample_and_fresh_meshes(&app, calls, 0);
}

#[cfg(feature = "canvas-grid-trial")]
#[test]
fn canvas_grid_trial_switch_only_invalidates_projected_canvas_terrain() {
    let mut app = app();
    for mode in [Mode::Canvas, Mode::Journey, Mode::Level(0)] {
        enter_mode(&mut app, mode);
        app.world_mut().resource_mut::<MapState>().active = true;
        advance(&mut app, 0.0);
        let counters = |app: &App| {
            let l = app.world().resource::<Layers>();
            (
                l.terrain_key,
                l.terrain_rebuilds,
                l.ink_rebuilds,
                l.dynamic_key.unwrap().projection,
            )
        };
        let (key, terrain, ink, projection) = counters(&app);
        for (toggle, enabled) in [true, true, false, false].into_iter().enumerate() {
            app.world_mut()
                .resource_mut::<Preferences>()
                .compact_canvas_grid = enabled;
            advance(&mut app, 0.0);
            let (key_after, terrain_after, ink_after, projection_after) = counters(&app);
            let expected_rebuilds = if mode == Mode::Canvas {
                1 + toggle as u64 / 2
            } else {
                0
            };
            assert_eq!(terrain_after - terrain, expected_rebuilds);
            assert_eq!(
                app.world().resource::<Layers>().compact_grid,
                mode == Mode::Canvas && enabled
            );
            assert_eq!(key_after, key);
            assert_eq!(ink_after, ink);
            assert_eq!(projection_after, projection);
        }
    }
}

#[test]
fn compact_grid_is_bounded_and_clipped_for_each_style() {
    let size = Vec2::new(960.0, 640.0);
    for center in [Vec2::ZERO, Vec2::splat(0.5), Vec2::new(-0.12898, 0.28211)] {
        for pitch in [
            f32::from_bits(9.0_f32.to_bits() - 1),
            9.0,
            9.049_65,
            16.0,
            80.0,
        ] {
            let p = Projection {
                center,
                pitch,
                origin: [i64::MIN, i64::MAX],
                content: map_view::layout(size, Some(MapScene::Canvas { revision: 0 })),
                dimensions: None,
            };
            let style = if pitch < GRID_MIN_PITCH {
                GridStyle::TenCell
            } else {
                GridStyle::Cells
            };
            let g = canvas_terrain(p, size, style);
            assert_eq!(
                canvas_terrain(p, size, GridStyle::Hidden).positions.len(),
                4
            );
            let [lo, hi] = p.visible();
            let bound = 1 + (hi[0] - lo[0] + 1) as usize + (hi[1] - lo[1] + 1) as usize;
            assert!(g.positions.len() <= 4 * bound);
            assert_eq!(g.positions.len() % 4, 0);
            assert_eq!(g.indices.len(), g.positions.len() / 4 * 6);
            assert!(
                g.colors[..4]
                    .iter()
                    .all(|c| *c == PAPER.to_linear().to_f32_array())
            );
            assert!(g.positions.len() > 4);
            let major = GRID.to_linear().to_f32_array();
            let minor = FINE_GRID.to_linear().to_f32_array();
            for (position, color) in g.positions[4..].iter().zip(&g.colors[4..]) {
                assert!(p.content.contains(Vec2::new(position[0], position[1])));
                assert!(*color == major || (style == GridStyle::TenCell && *color == minor));
            }
            assert!(g.colors.contains(&major));
            assert_eq!(g.colors.contains(&minor), style == GridStyle::TenCell);
        }
    }
}

#[test]
fn ten_cell_grid_keeps_major_lines_on_world_boundaries_when_panning() {
    let size = Vec2::new(240.0, 200.0);
    for origin in [[3, -4], [4, -3], [-(1 << 58), 1 << 59]] {
        let p = Projection {
            content: Rect::from_center_size(Vec2::ZERO, size),
            origin,
            center: Vec2::new(0.25, 0.75),
            pitch: 4.0,
            dimensions: None,
        };
        let g = canvas_terrain(p, size, GridStyle::TenCell);
        let mut major_lines = [Vec::new(), Vec::new()];
        let (quads, []) = g.positions[4..].as_chunks::<4>() else {
            panic!("grid geometry must contain whole strips");
        };
        for (quad, colors) in quads.iter().zip(g.colors[4..].as_chunks::<4>().0) {
            let points = quad.iter().map(|p| Vec2::new(p[0], p[1]));
            let min = points.clone().reduce(Vec2::min).unwrap();
            let max = points.reduce(Vec2::max).unwrap();
            let axis = usize::from((max - min).y < 1.0);
            if min[axis] <= p.content.min[axis] {
                continue; // This strip was clipped partway through its width.
            }
            let cell = (min[axis] / p.pitch + p.center[axis] + 0.5).round() as i64;
            assert_eq!(min[axis], (cell as f32 - 0.5 - p.center[axis]) * p.pitch);
            let major = (origin[axis] + cell).rem_euclid(10) == 0;
            let color = if major { GRID } else { FINE_GRID };
            assert_eq!(colors, &[color.to_linear().to_f32_array(); 4]);
            if major {
                major_lines[axis].push(cell);
            }
        }
        for lines in major_lines {
            assert!(lines.len() >= 4);
            assert!(lines.windows(2).all(|pair| pair[1] - pair[0] == 10));
        }
    }
}

#[cfg(feature = "sampler-live")]
fn live_size(app: &mut App, width: f32) {
    crate::tests::window_mut(app).resolution.set(width, 640.0);
    advance(app, 0.0);
}

#[cfg(feature = "sampler-live")]
fn warm_live(mode: Mode) -> App {
    let mut app = app();
    if mode == Mode::Level(0) {
        // Widen the render fixture without changing the one-move retry rule.
        app.world_mut().resource_mut::<Levels>().0[0].bounds = [[-30, -20], [30, 20]];
    }
    enter_mode(&mut app, mode);
    let mut map = app.world_mut().resource_mut::<MapState>();
    map.active = true;
    map.framing = map_view::Framing::Follow;
    for y in -13..=13 {
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([-28, y], [56, 0]);
    }
    {
        let mut layers = app.world_mut().resource_mut::<Layers>();
        assert_eq!(layers.live_sampler.resident_bytes(), 0);
        layers.live_sampler.set_enabled(true);
    }
    live_size(&mut app, 976.0);
    live_size(&mut app, 992.0);
    assert_eq!(
        app.world()
            .resource::<Layers>()
            .live_sampler
            .resident_bytes(),
        87_576
    );
    assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    app
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_retires_on_inspect_exit_and_disable_without_a_request() {
    for transition in 0..3 {
        let mut app = warm_live(Mode::Canvas);
        let calls = app.world().resource::<Layers>().settled_sampler_calls;
        match transition {
            0 => crate::tests::tap(&mut app, &[KeyCode::Backslash]),
            1 => app.world_mut().resource_mut::<MapState>().active = false,
            _ => app
                .world_mut()
                .resource_mut::<Layers>()
                .live_sampler
                .set_enabled(false),
        }
        advance(&mut app, 0.0);
        let layers = app.world().resource::<Layers>();
        assert_eq!(layers.settled_sampler_calls, calls);
        assert_eq!(layers.live_sampler.resident_bytes(), 0);
    }
}

#[cfg(feature = "map-layers")]
#[test]
fn pen_on_dots_do_not_consume_fullmap_lattice_edge_allowance() {
    let mut app = app();
    let q = app
        .world()
        .resource::<Layers>()
        .ink_key
        .unwrap()
        .projection
        .sample_count();
    let count = 32 * q + 3;
    for i in 0..count {
        app.world_mut().resource_mut::<Motion>().ink.dot(
            [0, 0],
            Vec2::new(0.1 + i as f32 / count as f32 * 0.25, 0.25),
        );
    }
    advance(&mut app, 0.0);
    let layers = app.world().resource::<Layers>();
    assert!(layers.settled_segments >= count);
    assert_eq!(layers.settled_strokes, 0);
    #[cfg(feature = "perf")]
    assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_pen_on_dot_falls_back_to_exact_reference_meshes() {
    let mut app = warm_live(Mode::Canvas);
    app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
    for key in [KeyCode::Quote, KeyCode::KeyF, KeyCode::KeyL, KeyCode::Quote] {
        crate::tests::tap(&mut app, &[key]);
    }
    let point = Vec2::new(0.5, 0.0);
    assert!(
        app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-9, 9, -9, 9])
            .contains(&(point, point))
    );
    let live = &app.world().resource::<Layers>().live_sampler;
    assert_eq!(
        live.fault(),
        Some("explicit pen-on dots require reference sampler")
    );
    assert_eq!(live.resident_bytes(), 0);
    assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    for width in [1008.0, 1024.0] {
        live_size(&mut app, width);
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .live_sampler
                .resident_bytes(),
            0
        );
        assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    }
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_none_pen_on_stamps_stay_private_until_public_commit() {
    use crate::tests::{finish_recording, start_recording, tap};
    for cancel in [true, false] {
        let mut app = warm_live(Mode::Canvas);
        app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
        let key = app.world().resource::<Layers>().ink_key;
        let revision = app.world().resource::<Motion>().ink.revision();
        start_recording(&mut app);
        app.world_mut().resource_mut::<Motion>().add_speed(4);
        tap(&mut app, &[KeyCode::KeyG]);
        app.world_mut().resource_mut::<Motion>().add_speed(998);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::Quote]);
        tap(&mut app, &[KeyCode::KeyJ]);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyG]);
        finish_recording(&mut app);
        assert!(app.world().resource::<Motion>().replaying());
        assert_eq!(app.world().resource::<Motion>().ink.revision(), revision);
        assert!(app.world().resource::<Layers>().ink_key == key);
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .live_sampler
                .resident_bytes(),
            87_576
        );
        assert_eq!(app.world().resource::<Layers>().live_sampler.fault(), None);
        if cancel {
            tap(&mut app, &[KeyCode::KeyC]);
            assert_eq!(app.world().resource::<Motion>().ink.revision(), revision);
            assert_eq!(
                app.world()
                    .resource::<Layers>()
                    .live_sampler
                    .resident_bytes(),
                87_576
            );
            assert_eq!(app.world().resource::<Layers>().live_sampler.fault(), None);
        } else {
            for _ in 0..64 {
                if !app.world().resource::<Motion>().replaying() {
                    break;
                }
                advance(&mut app, 0.0);
            }
            assert!(!app.world().resource::<Motion>().replaying());
            assert_ne!(app.world().resource::<Motion>().ink.revision(), revision);
            assert_eq!(
                app.world()
                    .resource::<Layers>()
                    .live_sampler
                    .resident_bytes(),
                0
            );
            assert_eq!(
                app.world().resource::<Layers>().live_sampler.fault(),
                Some("explicit pen-on dots require reference sampler")
            );
        }
        assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    }
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_bad_bank_falls_back_in_the_same_mesh_update() {
    let mut app = warm_live(Mode::Canvas);
    app.world_mut()
        .resource_mut::<Layers>()
        .live_sampler
        .corrupt_previous();
    live_size(&mut app, 1008.0);
    let live = &app.world().resource::<Layers>().live_sampler;
    assert_eq!(live.fault(), Some("invalid direction classification"));
    assert_eq!(live.resident_bytes(), 0);
    assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    for width in [1024.0, 1040.0] {
        live_size(&mut app, width);
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .live_sampler
                .resident_bytes(),
            0
        );
        assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    }
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_retires_on_clear_and_automatic_level_retry() {
    for mode in [Mode::Canvas, Mode::Level(0)] {
        let mut app = warm_live(mode);
        let generation = app.world().resource::<Game>().revision;
        if mode == Mode::Canvas {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Backspace);
            advance(&mut app, 0.0);
            for _ in 0..4 {
                advance(&mut app, 0.25);
            }
            assert_eq!(app.world().resource::<Game>().revision, generation);
        } else {
            crate::tests::tap(&mut app, &[KeyCode::Quote]); // Pen up keeps banks warm until retry.
            app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
            crate::tests::tap(&mut app, &[KeyCode::KeyL]);
            assert_eq!(
                app.world()
                    .resource::<Layers>()
                    .live_sampler
                    .resident_bytes(),
                87_576
            );
            for _ in 0..20 {
                advance(&mut app, 0.25);
            }
            assert_eq!(app.world().resource::<Game>().attempt, 2);
            assert_eq!(app.world().resource::<Game>().revision, generation + 1);
        }
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .live_sampler
                .resident_bytes(),
            0
        );
        assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
    }
}

#[cfg(feature = "sampler-live")]
#[test]
fn live_sampler_none_work_is_private_until_commit_and_cancel_keeps_public_ink() {
    use crate::tests::{finish_recording, start_recording, tap};
    let mut app = warm_live(Mode::Canvas);
    app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
    let key = app.world().resource::<Layers>().ink_key.unwrap();
    let calls = app.world().resource::<Layers>().settled_sampler_calls;
    for cancel in [true, false] {
        start_recording(&mut app);
        app.world_mut().resource_mut::<Motion>().add_speed(4);
        tap(&mut app, &[KeyCode::KeyG]);
        app.world_mut().resource_mut::<Motion>().add_speed(998);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyJ]);
        tap(&mut app, &[KeyCode::KeyG]);
        tap(&mut app, &[KeyCode::KeyG]);
        finish_recording(&mut app);
        assert!(app.world().resource::<Motion>().replaying());
        assert!(app.world().resource::<Layers>().ink_key == Some(key));
        assert_eq!(
            app.world()
                .resource::<Layers>()
                .live_sampler
                .resident_bytes(),
            87_576
        );
        if cancel {
            tap(&mut app, &[KeyCode::KeyC]);
            let layers = app.world().resource::<Layers>();
            assert!(layers.ink_key == Some(key));
            assert_eq!(layers.settled_sampler_calls, calls);
            assert_eq!(layers.live_sampler.resident_bytes(), 87_576);
        } else {
            for _ in 0..30 {
                advance(&mut app, 0.0);
                if !app.world().resource::<Motion>().replaying() {
                    break;
                }
                let layers = app.world().resource::<Layers>();
                assert!(layers.ink_key == Some(key));
                assert_eq!(layers.settled_sampler_calls, calls);
                assert_eq!(layers.live_sampler.resident_bytes(), 87_576);
            }
            assert!(!app.world().resource::<Motion>().replaying());
            let layers = app.world().resource::<Layers>();
            assert!(layers.ink_key.unwrap().revision > key.revision);
            assert_eq!(layers.settled_sampler_calls, calls + 1);
            assert_eq!(layers.live_sampler.resident_bytes(), 0);
            assert_shadow_sample_and_fresh_meshes(&app, 0, 0);
        }
    }
}

#[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
mod settled_payload {
    use super::*;
    use crate::tests::{finish_recording, start_recording, tap};
    use bevy::{render::render_resource::AsBindGroupShaderType, sprite_render::AlphaMode2d};
    use settled_payload_trial::Arm;

    fn request(app: &mut App, enabled: bool) {
        app.world_mut()
            .resource_mut::<Preferences>()
            .compact_settled_payload = enabled;
    }

    fn counts(app: &App) -> [u64; 5] {
        let l = app.world().resource::<Layers>();
        [
            l.ink_rebuilds,
            l.settled_rebuilds,
            l.settled_sampler_calls,
            l.tip_rebuilds,
            l.terrain_rebuilds,
        ]
    }

    fn assert_pair(app: &App, arm: Arm) -> [AssetId<ColorMaterial>; 2] {
        let world = app.world();
        let layers = world.resource::<Layers>();
        let key = layers.ink_key.unwrap();
        assert_eq!(key.arm, arm);
        assert_eq!(layers.settled_key.unwrap().arm, arm);
        let p = key.projection;
        let [low, high] = p.visible();
        let trace = world.resource::<Motion>().ink.segments(
            p.origin,
            [low[0] as i32, high[0] as i32, low[1] as i32, high[1] as i32],
        );
        let (reference, _) = map_ink::layers(grid(p), &trace, p.content, p.sample_count());
        let meshes = world.resource::<Assets<Mesh>>();
        let materials = world.resource::<Assets<ColorMaterial>>();
        [SETTLED_HALO, 1]
            .into_iter()
            .zip(layers.settled_payload.entities)
            .zip(reference)
            .zip([PAPER, art::BODY_INK])
            .map(|(((slot, entity), reference), color)| {
                let compact = arm == Arm::Compact && !reference.positions.is_empty();
                let reference = nonempty(reference);
                assert_eq!(world.get::<Mesh2d>(entity).unwrap().0, layers.meshes[slot]);
                let mesh = meshes.get(&layers.meshes[slot]).unwrap();
                let bytes = |mesh: &Mesh| {
                    mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                        .unwrap()
                        .get_bytes()
                        .to_vec()
                };
                assert_eq!(bytes(mesh), bytes(&reference));
                let (Some(Indices::U32(indices)), Some(Indices::U32(reference_indices))) =
                    (mesh.indices(), reference.indices())
                else {
                    panic!("U32 indices")
                };
                assert_eq!(indices, reference_indices);
                let actual_color = mesh.attribute(Mesh::ATTRIBUTE_COLOR);
                if compact {
                    assert!(actual_color.is_none());
                    assert_eq!(mesh.attributes().count(), 1);
                } else {
                    assert_eq!(
                        actual_color.unwrap().get_bytes(),
                        reference
                            .attribute(Mesh::ATTRIBUTE_COLOR)
                            .unwrap()
                            .get_bytes()
                    );
                }
                let id = world
                    .get::<MeshMaterial2d<ColorMaterial>>(entity)
                    .unwrap()
                    .0
                    .id();
                let material = materials.get(id).unwrap();
                assert_eq!(material.alpha_mode, AlphaMode2d::Opaque);
                assert!(material.texture.is_none());
                let uniform: bevy::sprite_render::ColorMaterialUniform =
                    material.as_bind_group_shader_type(&default());
                let expected = if compact { color } else { Color::WHITE };
                assert_eq!(
                    uniform.color.to_array().map(f32::to_bits),
                    expected.to_linear().to_f32_array().map(f32::to_bits)
                );
                assert_eq!(uniform.flags, 0, "opaque and textureless shader flags");
                id
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    }

    fn inspect_canvas() -> App {
        let mut app = app();
        enter_mode(&mut app, Mode::Canvas);
        app.world_mut().resource_mut::<MapState>().framing = map_view::Framing::Inspect;
        advance(&mut app, 0.0);
        app
    }

    #[test]
    fn fixed_inspect_arm_changes_replace_only_settled_pair_and_reject_bad_ink_same_update() {
        let mut app = inspect_canvas();
        {
            let mut m = app.world_mut().resource_mut::<Motion>();
            m.ink.record([-30, 0], [60, 0]);
            m.tick(
                0.0,
                &[Direction::Up],
                [false; 4],
                true,
                false,
                Vec2::new(960.0, 640.0),
            );
            m.tick(
                crate::motion::STEP_SECONDS * 0.25,
                &[],
                [false; 4],
                true,
                false,
                Vec2::new(960.0, 640.0),
            );
        }
        advance(&mut app, 0.0);
        let white = assert_pair(&app, Arm::Reference);
        assert_eq!(white[0], white[1]);
        let l = app.world().resource::<Layers>();
        let tip = l.tip_key;
        assert!(tip.unwrap().tip.is_some());
        let marker = l.dynamic_key;
        let positions = mesh_positions(&app);
        let before = counts(&app);
        let mut solid = None;
        for (i, arm) in [Arm::Compact, Arm::Reference, Arm::Compact]
            .into_iter()
            .enumerate()
        {
            request(&mut app, arm == Arm::Compact);
            advance(&mut app, 0.0);
            let ids = assert_pair(&app, arm);
            if arm == Arm::Compact {
                assert_ne!(ids[0], ids[1]);
                assert_eq!(ids, *solid.get_or_insert(ids));
            } else {
                assert_eq!(ids, white);
            }
            let n = i as u64 + 1;
            let expected = [
                before[0] + n,
                before[1] + n,
                before[2] + n,
                before[3],
                before[4],
            ];
            assert_eq!(counts(&app), expected);
            for _ in 0..3 {
                advance(&mut app, 0.0);
            }
            assert_eq!(
                counts(&app),
                expected,
                "fixed Inspect must not request more meshes"
            );
        }
        app.world_mut()
            .resource_mut::<Layers>()
            .settled_payload
            .reject_ink_color = true;
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, -3], [0, 6]);
        advance(&mut app, 0.0);
        assert_eq!(assert_pair(&app, Arm::Reference), white);
        let l = app.world().resource::<Layers>();
        assert!(l.tip_key == tip && l.dynamic_key == marker);
        for i in [0, 2, TIP_HALO, TIP_INK] {
            assert_eq!(mesh_positions(&app)[i], positions[i]);
        }
        let after = [
            before[0] + 4,
            before[1] + 4,
            before[2] + 4,
            before[3],
            before[4],
        ];
        assert_eq!(counts(&app), after);
        let mut q = app.world_mut().query::<(&FullNode, &Transform)>();
        let mut depths = [0.0; 4];
        for (node, transform) in q.iter(app.world()) {
            let slot = match node {
                FullNode::SettledHalo => 0,
                FullNode::TipHalo => 1,
                FullNode::Ink => 2,
                FullNode::TipInk => 3,
                _ => continue,
            };
            depths[slot] = transform.translation.z;
        }
        assert_eq!(depths, [116.0, 116.1, 116.2, 116.3]);
        app.world_mut()
            .resource_mut::<Layers>()
            .settled_payload
            .reject_ink_color = false;
        for enabled in [true, false, true] {
            request(&mut app, enabled);
            advance(&mut app, 0.0);
            assert_eq!(counts(&app), after);
            assert_eq!(assert_pair(&app, Arm::Reference), white);
        }
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([-2, 2], [5, 5]);
        advance(&mut app, 0.0);
        assert_eq!(
            assert_pair(&app, Arm::Reference),
            white,
            "quarantine survives future rebuilds"
        );
    }

    #[test]
    fn settled_payload_is_canvas_projection_only_and_clear_exit_retry_use_current_ink() {
        let mut app = inspect_canvas();
        let white = assert_pair(&app, Arm::Reference);
        request(&mut app, true);
        advance(&mut app, 0.0);
        assert_ne!(assert_pair(&app, Arm::Compact), white);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Backspace);
        advance(&mut app, 0.0);
        for _ in 0..4 {
            advance(&mut app, 0.25);
        }
        let m = app.world().resource::<Motion>();
        assert!(m.ink.segments([0, 0], [-5, 5, -5, 5]).is_empty());
        assert_eq!(
            assert_pair(&app, Arm::Compact),
            white,
            "clear immediately replaces both meshes with white sentinels"
        );
        app.world_mut().resource_mut::<MapState>().active = false;
        let before = counts(&app);
        request(&mut app, false);
        advance(&mut app, 0.0);
        request(&mut app, true);
        advance(&mut app, 0.0);
        assert_eq!(counts(&app), before, "no projected map, no requests");
        enter_mode(&mut app, Mode::Hub);
        assert!(!app.world().resource::<MapState>().active);
        for mode in [Mode::Journey, Mode::Level(0), Mode::Canvas] {
            enter_mode(&mut app, mode);
            app.world_mut().resource_mut::<MapState>().active = true;
            advance(&mut app, 0.0);
            if mode == Mode::Canvas {
                assert_ne!(assert_pair(&app, Arm::Compact), white);
            } else {
                let before = counts(&app);
                request(&mut app, false);
                advance(&mut app, 0.0);
                request(&mut app, true);
                advance(&mut app, 0.0);
                assert_eq!(counts(&app), before);
                assert_eq!(assert_pair(&app, Arm::Reference), white);
            }
            if mode == Mode::Level(0) {
                let generation = app.world().resource::<Game>().revision;
                app.world_mut().resource_mut::<Preferences>().motion =
                    crate::motion::MotionMode::None;
                tap(&mut app, &[KeyCode::KeyL]);
                for _ in 0..20 {
                    advance(&mut app, 0.25);
                }
                assert_eq!(app.world().resource::<Game>().attempt, 2);
                let key = app.world().resource::<Layers>().ink_key.unwrap();
                assert_eq!(key.attempt, generation + 1);
                assert_eq!(key.revision, 0);
                assert_eq!(assert_pair(&app, Arm::Reference), white);
            }
        }
    }

    #[test]
    fn settled_payload_reads_only_public_pen_and_none_ink_until_atomic_commit() {
        let mut app = inspect_canvas();
        request(&mut app, true);
        app.world_mut().resource_mut::<Preferences>().motion = crate::motion::MotionMode::None;
        advance(&mut app, 0.0);
        let ids = assert_pair(&app, Arm::Compact);
        let before = counts(&app);
        let public = app.world().resource::<Layers>().ink_key;
        tap(&mut app, &[KeyCode::Quote]);
        tap(&mut app, &[KeyCode::KeyL]);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        assert!(app.world().resource::<Layers>().ink_key == public);
        assert_eq!(counts(&app), before);
        tap(&mut app, &[KeyCode::Quote]);
        // The live transition to pen-down publishes a dot immediately. Use
        // that public state as the baseline for private playback and cancel.
        let stamped = app.world().resource::<Layers>().ink_key;
        assert!(stamped.unwrap().revision > public.unwrap().revision);
        let public = stamped;
        let before = counts(&app);
        for cancel in [true, false] {
            start_recording(&mut app);
            app.world_mut().resource_mut::<Motion>().add_speed(4);
            tap(&mut app, &[KeyCode::KeyG]);
            app.world_mut().resource_mut::<Motion>().add_speed(998);
            tap(&mut app, &[KeyCode::KeyG]);
            tap(&mut app, &[KeyCode::KeyJ]);
            tap(&mut app, &[KeyCode::KeyG]);
            tap(&mut app, &[KeyCode::KeyG]);
            finish_recording(&mut app);
            assert!(app.world().resource::<Motion>().replaying());
            assert!(app.world().resource::<Layers>().ink_key == public);
            assert_eq!(counts(&app), before);
            if cancel {
                tap(&mut app, &[KeyCode::KeyC]);
                assert!(!app.world().resource::<Motion>().replaying());
                assert!(app.world().resource::<Layers>().ink_key == public);
                assert_eq!(counts(&app), before);
            } else {
                for _ in 0..30 {
                    advance(&mut app, 0.0);
                    if !app.world().resource::<Motion>().replaying() {
                        break;
                    }
                    assert!(app.world().resource::<Layers>().ink_key == public);
                    assert_eq!(counts(&app), before);
                }
                let motion = app.world().resource::<Motion>();
                let key = app.world().resource::<Layers>().ink_key.unwrap();
                assert!(!motion.replaying());
                assert_eq!(key.revision, motion.ink.revision());
                assert!(key.revision > public.unwrap().revision);
                assert!(key.tip.is_none());
                assert_eq!(
                    counts(&app),
                    [
                        before[0] + 1,
                        before[1] + 1,
                        before[2] + 1,
                        before[3],
                        before[4]
                    ]
                );
                assert_eq!(assert_pair(&app, Arm::Compact), ids);
            }
        }
    }
}
