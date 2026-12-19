//! Fullmap adapter regressions use the same drive/Game systems as ordinary play.
use crate::tests::{advance, finish_recording, mode_app, start_recording, tap};
use crate::*;

fn app(active: bool) -> App {
    let mut app = mode_app(Mode::Level(0));
    app.add_systems(Update, minimap::fullmap::reconcile.after(game::update));
    app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
    advance(&mut app, 0.0);
    if active {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Equal);
        advance(&mut app, 0.0);
        for _ in 0..11 {
            advance(&mut app, 0.1);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Equal);
        advance(&mut app, 0.0);
        assert!(app.world().resource::<map_view::MapState>().active);
    } else {
        for _ in 0..11 {
            advance(&mut app, 0.1);
        }
    }
    app
}
#[test]
fn normal_canvas_pan_and_follow_are_independent_of_movement() {
    fn cameras(app: &App) -> (Vec2, Vec2) {
        let world = app.world();
        let pose = world.resource::<Motion>().pose(false);
        let view = map_view::display_pose(Some(world.resource::<map_view::MapState>()), pose);
        let origin = crate::world::relative(pose.origin, [0, 0]) * motion::CELL;
        (origin + pose.camera, origin + view.camera)
    }

    let mut app = mode_app(Mode::Canvas);
    advance(&mut app, 0.0);
    let (start, _) = cameras(&app);
    let position = app.world().resource::<Motion>().exact_position();
    tap(&mut app, &[KeyCode::ArrowRight, KeyCode::ArrowDown]);
    let parked = start + Vec2::new(motion::CELL, -motion::CELL);
    assert_eq!(cameras(&app), (start, parked));
    assert_eq!(app.world().resource::<Motion>().exact_position(), position);

    tap(&mut app, &[KeyCode::KeyL]);
    assert_ne!(app.world().resource::<Motion>().exact_position(), position);
    assert_eq!(cameras(&app).1, parked);
    tap(&mut app, &[KeyCode::Backslash]);
    let (followed, view) = cameras(&app);
    assert_eq!(view, parked);
    assert_eq!(view, followed);
    tap(&mut app, &[KeyCode::Backslash]);
    for _ in 0..5 {
        tap(&mut app, &[KeyCode::KeyJ]);
    }
    assert_eq!(cameras(&app).1, followed);
    assert_ne!(cameras(&app).0, followed);

    let position = app.world().resource::<Motion>().exact_position();
    tap(&mut app, &[KeyCode::Backslash]);
    let motion = app.world().resource::<Motion>();
    let pose = motion.pose(false);
    assert_eq!(pose.camera, pose.ground);
    assert_eq!(motion.exact_position(), position);
}

#[test]
fn normal_canvas_zoom_uses_fullmap_stops_without_changing_the_center() {
    fn view(app: &App) -> (Vec2, f32) {
        let world = app.world();
        let map = world.resource::<map_view::MapState>();
        let pose = map_view::display_pose(Some(map), world.resource::<Motion>().pose(false));
        let (center, scale) = canvas_framing(&pose, Some(map));
        (center, motion::CELL / scale)
    }

    let mut app = mode_app(Mode::Canvas);
    advance(&mut app, 0.0);
    let (mut center, pitch) = view(&app);
    assert_eq!(pitch, 80.0);
    for (pitch, stride) in [
        (24.0, 2.0),
        (16.0, 3.0),
        (9.0, 5.0),
        (4.0, 10.0),
        (4.0, 10.0),
    ] {
        tap(&mut app, &[KeyCode::KeyI]);
        assert_eq!(view(&app), (center, pitch));
        tap(&mut app, &[KeyCode::ArrowRight]);
        center.x += stride * motion::CELL;
        assert_eq!(view(&app), (center, pitch));
    }
    tap(&mut app, &[KeyCode::KeyI, KeyCode::KeyO]);
    assert_eq!(view(&app), (center, 4.0));
    for pitch in [9.0, 16.0, 24.0, 80.0, 80.0] {
        tap(&mut app, &[KeyCode::KeyO]);
        assert_eq!(view(&app), (center, pitch));
    }
    tap(&mut app, &[KeyCode::KeyI, KeyCode::Backslash]);
    assert_eq!(
        view(&app),
        (app.world().resource::<Motion>().pose(false).camera, 24.0)
    );
}

#[test]
fn live_recorded_batch_completion_and_hub_match_normal_in_all_motion_modes() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut normal = app(false);
        let mut full = app(true);
        for app in [&mut normal, &mut full] {
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            start_recording(app);
            tap(app, &[KeyCode::KeyS]);
            tap(app, &[KeyCode::KeyL]);
            // Navigation must not be recorded or consume the single batch budget.
            tap(app, &[KeyCode::Backslash]);
            tap(app, &[KeyCode::Equal]);
            tap(app, &[KeyCode::ArrowLeft]);
            tap(app, &[KeyCode::KeyL]);
            finish_recording(app);
            for _ in 0..200 {
                advance(app, 0.01);
            }
        }
        assert_eq!(normal.world().resource::<Game>().mode, Mode::Hub);
        assert_eq!(
            normal.world().resource::<Game>().revision,
            full.world().resource::<Game>().revision
        );
        assert_eq!(
            normal.world().resource::<Motion>().exact_position(),
            full.world().resource::<Motion>().exact_position()
        );
        assert!(!full.world().resource::<map_view::MapState>().active);
    }
}
#[test]
fn budget_retry_keeps_fullmap_but_resets_follow_and_ink() {
    let mut app = app(true);
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Inspect
    );
    let revision = app.world().resource::<Game>().revision;
    tap(&mut app, &[KeyCode::KeyL]);
    for _ in 0..100 {
        advance(&mut app, 0.01);
    }
    let game = app.world().resource::<Game>();
    assert_eq!(game.attempt, 2);
    assert!(game.revision > revision);
    let map = app.world().resource::<map_view::MapState>();
    assert!(map.active);
    assert_eq!(map.framing, map_view::Framing::Follow);
    let ink = app
        .world()
        .resource::<Motion>()
        .ink
        .segments([0, 0], [-1, 5, -1, 1]);
    assert_eq!(ink, vec![(Vec2::ZERO, Vec2::ZERO)]);
}
#[test]
fn invisible_pointer_targets_do_not_charge_or_toggle_but_keyboard_stays_live() {
    let mut app = app(true);
    app.world_mut().resource_mut::<Pointer>().captured = Some(Direction::Right);
    let size = Vec2::new(960.0, 640.0);
    let p = speed_key_position(2, size);
    tests::window_mut(&mut app)
        .set_cursor_position(Some(Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y)));
    app.world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    advance(&mut app, 0.0);
    assert!(app.world().resource::<Pointer>().captured.is_none());
    assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
    tap(&mut app, &[KeyCode::KeyF]);
    tap(&mut app, &[KeyCode::KeyD]);
    assert_eq!(app.world().resource::<Motion>().distance_label(), "5.5");
    assert!(app.world().resource::<Motion>().has_fractional_distance());
    tap(&mut app, &[KeyCode::Tab]);
    assert!(app.world().resource::<Preferences>().controls_hidden);
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Inspect
    );
}
#[test]
fn clipboard_pending_does_not_skip_map_holds_or_navigation() {
    let mut app = app(true);
    app.world_mut()
        .resource_mut::<buffer::TextBuffer>()
        .paste("gllg");
    assert!(app.world().resource::<buffer::TextBuffer>().pending());
    // Existing clipboard program is driven by the authoritative adapter, while map input precedes its early return.
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Inspect
    );
}

#[test]
fn automatic_advance_retains_fullmap_and_final_level_returns_to_hub() {
    let mut app = app(true);
    app.world_mut().resource_mut::<Levels>().0.push(
        level::Level::parse(
            r#"{"id":"second","name":"Second","order":1,"max_moves":1,"map":["S.T"]}"#,
        )
        .unwrap(),
    );
    tap(&mut app, &[KeyCode::Backslash]);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    start_recording(&mut app);
    tap(&mut app, &[KeyCode::KeyS]);
    tap(&mut app, &[KeyCode::KeyL]);
    tap(&mut app, &[KeyCode::KeyL]);
    finish_recording(&mut app);
    assert_eq!(app.world().resource::<Motion>().moves(), 1);
    for _ in 0..100 {
        advance(&mut app, 0.01);
    }
    assert_eq!(app.world().resource::<Game>().mode, Mode::Level(1));
    let map = app.world().resource::<map_view::MapState>();
    assert!(map.active);
    assert_eq!(map.framing, map_view::Framing::Follow);
    assert_eq!(app.world().resource::<Motion>().moves(), 0);
    assert_eq!(
        app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-1, 5, -1, 1]),
        vec![(Vec2::ZERO, Vec2::ZERO)]
    );
    tap(&mut app, &[KeyCode::KeyA]);
    tap(&mut app, &[KeyCode::KeyL]);
    for _ in 0..100 {
        advance(&mut app, 0.01);
    }
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    assert!(!app.world().resource::<map_view::MapState>().active);
}

#[test]
fn keyboard_direction_held_through_entry_keeps_moving_without_a_fresh_edge() {
    let mut app = app(false);
    let json = format!(
        r#"{{"id":"long","name":"Long","order":0,"max_moves":1024,"map":["S{}T"]}}"#,
        ".".repeat(82)
    );
    app.world_mut()
        .insert_resource(Levels(vec![level::Level::parse(&json).unwrap()]));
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
    {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Equal);
        keys.press(KeyCode::KeyL);
    }
    advance(&mut app, 0.0);
    for _ in 0..11 {
        advance(&mut app, 0.1);
    }
    assert!(app.world().resource::<map_view::MapState>().active);
    let before = app.world().resource::<Motion>().moves();
    for _ in 0..6 {
        advance(&mut app, 0.1);
    }
    assert!(app.world().resource::<Motion>().moves() > before);
    assert!(
        app.world()
            .resource::<ButtonInput<KeyCode>>()
            .pressed(KeyCode::KeyL)
    );
}

#[test]
fn escape_exit_rejects_hidden_mouse_targets_until_a_new_normal_view_click() {
    let size = Vec2::new(960.0, 640.0);
    for hit in [
        Hit::Key(Direction::Right),
        Hit::Speed(2),
        Hit::MinusHalf,
        Hit::Sound,
        Hit::Controls,
    ] {
        let mut app = app(true);
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        let utility = scene::UtilityLayout::for_game(size, Some(app.world().resource::<Game>()));
        let point = match hit {
            Hit::Key(direction) => key_position(direction, size),
            Hit::Speed(index) => speed_key_position(index, size),
            Hit::MinusHalf => scene::minus_half_position(size),
            Hit::Sound => utility.row(1) + Vec2::X,
            Hit::Controls => utility.row(0) + Vec2::X,
        };
        let cursor = Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y);
        assert_eq!(hit_at_layout(cursor, size, &utility), Some(hit));
        tests::window_mut(&mut app).set_cursor_position(Some(cursor));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        advance(&mut app, 0.0); // Exit and hidden-target click occur together.
        assert!(!app.world().resource::<map_view::MapState>().active);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cycle_repeats(), 1, "exit-frame {hit:?} charged");
        assert!(
            !motion.has_fractional_distance(),
            "exit-frame {hit:?} changed F"
        );
        assert_eq!(motion.exact_position(), world::Position::whole([0, 0]));
        assert_eq!(motion.moves(), 0, "exit-frame {hit:?} moved");
        assert!(app.world().resource::<Pointer>().captured.is_none());
        let prefs = app.world().resource::<Preferences>();
        assert!(!prefs.muted);
        assert_eq!(prefs.motion, MotionMode::None);
        assert!(!prefs.controls_hidden);
        assert_eq!(prefs.minimap_size, 3);

        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        advance(&mut app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.0); // A new press sees the now-visible normal controls.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        let motion = app.world().resource::<Motion>();
        let prefs = app.world().resource::<Preferences>();
        match hit {
            Hit::Key(_) => {
                assert_eq!(motion.exact_position(), world::Position::whole([1, 0]));
                assert_eq!(motion.moves(), 1);
            }
            Hit::Speed(_) => assert_eq!(motion.cycle_repeats(), 6),
            Hit::MinusHalf => assert!(motion.has_fractional_distance()),
            Hit::Sound => assert!(prefs.muted),
            Hit::Controls => assert!(prefs.controls_hidden),
        }
    }
}

fn journey_app(active: bool) -> App {
    let mut app = mode_app(Mode::Journey);
    app.add_systems(Update, minimap::fullmap::reconcile.after(game::update));
    app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
    advance(&mut app, 0.0);
    if active {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Equal);
        advance(&mut app, 0.0);
    }
    for _ in 0..11 {
        advance(&mut app, 0.1);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Equal);
    advance(&mut app, 0.0);
    assert_eq!(app.world().resource::<map_view::MapState>().active, active);
    app
}
#[test]
fn journey_actual_hold_entry_recorded_mission_replacement_preserves_view_and_visit_ink() {
    let mut normal = journey_app(false);
    let mut full = journey_app(true);
    for app in [&mut normal, &mut full] {
        let mut motion = Motion::new(Terrain::empty());
        motion.cell = [1, 0];
        app.insert_resource(motion);
        app.insert_resource(Mission::fixed([3, 0]));
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        tap(app, &[KeyCode::ArrowRight]);
    }
    let context = minimap::fullmap::context(
        Some(full.world().resource::<Game>()),
        Some(full.world().resource::<Levels>()),
        full.world().resource::<Motion>(),
        Vec2::new(960.0, 640.0),
        true,
        0.0,
    );
    let before = full
        .world()
        .resource::<map_view::MapState>()
        .projection(context)
        .unwrap();
    let revision = full.world().resource::<Game>().revision;
    for app in [&mut normal, &mut full] {
        start_recording(app);
        tap(app, &[KeyCode::KeyL]);
        tap(app, &[KeyCode::KeyL]);
        finish_recording(app);
    }
    assert_eq!(full.world().resource::<Mission>().completed, 1);
    assert_ne!(full.world().resource::<Mission>().target, [3, 0]);
    assert_eq!(full.world().resource::<Game>().revision, revision);
    assert_eq!(full.world().resource::<Motion>().moves(), 1);
    assert_eq!(
        full.world().resource::<Motion>().exact_position(),
        normal.world().resource::<Motion>().exact_position()
    );
    assert_eq!(
        full.world().resource::<Mission>().elapsed,
        normal.world().resource::<Mission>().elapsed
    );
    let mut a = full
        .world()
        .resource::<Motion>()
        .ink
        .segments([0, 0], [-10, 10, -10, 10]);
    let mut b = normal
        .world()
        .resource::<Motion>()
        .ink
        .segments([0, 0], [-10, 10, -10, 10]);
    let sort =
        |v: &mut Vec<(Vec2, Vec2)>| v.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    sort(&mut a);
    sort(&mut b);
    assert_eq!(a, b);
    assert!(a.len() > 1);
    assert_eq!(
        full.world()
            .resource::<map_view::MapState>()
            .projection(context)
            .unwrap(),
        before
    );
    tap(&mut full, &[KeyCode::KeyA]);
    tap(&mut full, &[KeyCode::KeyA]);
    tap(&mut full, &[KeyCode::KeyH]); // Exact final hub landing at 0:0.
    assert_eq!(full.world().resource::<Game>().mode, Mode::Hub);
    assert!(!full.world().resource::<map_view::MapState>().active);
    let mut hub = mode_app(Mode::Hub);
    hub.world_mut().resource_mut::<Preferences>().minimap_size = 3;
    advance(&mut hub, 0.0);
    hub.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Equal);
    advance(&mut hub, 0.0);
    for _ in 0..12 {
        advance(&mut hub, 0.1);
    }
    assert!(!hub.world().resource::<map_view::MapState>().active);
}

fn projection(app: &App) -> Option<map_view::Projection> {
    let ctx = minimap::fullmap::context(
        Some(app.world().resource::<Game>()),
        Some(app.world().resource::<Levels>()),
        app.world().resource::<Motion>(),
        Vec2::new(960.0, 640.0),
        true,
        0.0,
    );
    app.world().resource::<map_view::MapState>().projection(ctx)
}
#[test]
fn brackets_are_inert_and_only_movement_is_recorded_in_normal_and_fullmap() {
    for journey in [false, true] {
        for active in [false, true] {
            let mut app = if journey {
                journey_app(active)
            } else {
                app(active)
            };
            app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
            if active {
                tap(&mut app, &[KeyCode::Equal]);
                tap(&mut app, &[KeyCode::ArrowRight]);
            }
            for follow in [false, true] {
                if follow {
                    tap(&mut app, &[KeyCode::Backslash]);
                }
                let before = projection(&app);
                let framing = app.world().resource::<map_view::MapState>().framing;
                for key in [KeyCode::BracketLeft, KeyCode::BracketRight] {
                    tap(&mut app, &[key]);
                }
                assert_eq!(projection(&app), before);
                assert_eq!(
                    app.world().resource::<map_view::MapState>().framing,
                    framing
                );
                assert_eq!(app.world().resource::<Motion>().moves(), 0);
                assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
                assert_eq!(app.world().resource::<Motion>().last_move_text(), None);
            }
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::Backslash]);
            tap(&mut app, &[KeyCode::BracketLeft, KeyCode::BracketRight]);
            tap(&mut app, &[KeyCode::KeyL]);
            finish_recording(&mut app);
            let motion = app.world().resource::<Motion>();
            assert_eq!(motion.moves(), 1);
            assert_eq!(motion.cell, [1, 0]);
            assert_eq!(motion.last_move_text(), Some("glg"));
            assert!(command::parse("g[l]g").is_none());
            assert!(command::parse("\\").is_none());
        }
    }
}
#[test]
fn physical_backslash_toggle_is_edge_only_and_latched_through_modifiers_focus_and_stall() {
    let mut app = app(true);
    tap(&mut app, &[KeyCode::Backslash]);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Backslash);
    advance(&mut app, 0.0);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Follow
    );
    for _ in 0..5 {
        advance(&mut app, 0.1);
    }
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Follow
    );
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Backslash);
    advance(&mut app, 0.0);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Follow
    );
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Inspect
    );
    for gate in 0..3 {
        if gate == 0 {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::ControlLeft);
        }
        if gate == 1 {
            tests::window_mut(&mut app).focused = false;
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Backslash);
        advance(&mut app, if gate == 2 { 0.3 } else { 0.0 });
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::ControlLeft);
        tests::window_mut(&mut app).focused = true;
        advance(&mut app, 0.0);
        assert_eq!(
            app.world().resource::<map_view::MapState>().framing,
            map_view::Framing::Inspect
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Backslash);
        advance(&mut app, 0.0);
    }
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(
        app.world().resource::<map_view::MapState>().framing,
        map_view::Framing::Follow
    );
    assert_eq!(app.world().resource::<Motion>().moves(), 0);
    assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
}

#[test]
fn pen_up_fullmap_follow_uses_public_animated_endpoint_without_ink_tip() {
    for finite in [false, true] {
        let mut app = if finite { app(true) } else { journey_app(true) };
        let mut motion = Motion::new(Terrain::empty());
        motion.cell = [1, 0];
        let input = command::Command::ReverseInk.input(&mut motion);
        motion.handle_input(input, 0.0, true, MotionMode::Full, Vec2::new(960.0, 640.0));
        let input = command::Command::Move(vec![Direction::Right]).input(&mut motion);
        motion.handle_input(input, 0.0, true, MotionMode::Full, Vec2::new(960.0, 640.0));
        let revision_with_start_dot = motion.ink.revision();
        assert_eq!(revision_with_start_dot, 1);
        app.insert_resource(motion);
        for _ in 0..3 {
            advance(&mut app, 0.03);
            let m = app.world().resource::<Motion>();
            assert!(m.trace_tip(m.cell).is_none());
            let (_, end) = m.public_travel(m.cell).expect("animated public travel");
            let p = projection(&app).unwrap();
            let public = map_view::MapPoint::new(m.cell, end);
            let context = minimap::fullmap::context(
                Some(app.world().resource::<Game>()),
                Some(app.world().resource::<Levels>()),
                m,
                Vec2::new(960.0, 640.0),
                true,
                0.0,
            );
            assert_eq!(context.player, public);
            let point = p.project(public.relative(p.origin));
            assert!(p.content.contains(point));
            if !finite {
                assert!(point.distance(p.content.center()) < 0.001);
            }
            assert_eq!(m.ink.revision(), revision_with_start_dot);
        }
    }
}
