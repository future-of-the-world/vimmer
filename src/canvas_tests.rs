//! Canvas admission, uninterrupted drawing and deliberate return-to-hub input.
#[path = "canvas_control_tests.rs"]
mod controls;
use crate::{
    Preferences,
    buffer::TextBuffer,
    game::{CANVAS_PORTAL, Game, HeldAction, Mode},
    level::Levels,
    map_view::{Framing, MapState},
    minimap::fullmap,
    mission::Mission,
    motion::{Direction, Motion, MotionMode},
    tests::{advance, finish_recording, mode_app, start_recording, tap, window_mut},
};
use bevy::prelude::*;

fn press_escape(app: &mut App) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Escape);
    advance(app, 0.0);
}

fn release_escape(app: &mut App) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Escape);
    advance(app, 0.0);
}

fn hold_second(app: &mut App) {
    for _ in 0..4 {
        advance(app, 0.25);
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

fn assert_clean(app: &App) {
    let motion = app.world().resource::<Motion>();
    assert_eq!(
        motion.exact_position(),
        crate::world::Position::whole([0, 0])
    );
    assert_eq!(motion.moves(), 0);
    assert_eq!(motion.cycle_repeats(), 1);
    assert!(!motion.recording() && !motion.replaying() && !motion.moving());
    assert_eq!(motion.ink.revision(), 0);
    let segments = motion.ink.segments([0, 0], [-10, 10, -10, 10]);
    match app.world().resource::<Game>().mode {
        Mode::Canvas => assert!(segments.is_empty()),
        Mode::Hub => assert_eq!(segments, [(Vec2::ZERO, Vec2::ZERO)]),
        mode => panic!("unexpected mode: {mode:?}"),
    }
}

#[test]
fn canvas_is_selected_by_an_exact_downward_landing_and_starts_empty() {
    let mut app = mode_app(Mode::Hub);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    tap(&mut app, &[KeyCode::KeyA]);
    tap(&mut app, &[KeyCode::KeyJ]);
    assert_eq!(CANVAS_PORTAL, [0, -2]);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    assert_clean(&app);
    let terrain = app.world().resource::<Motion>().terrain();
    for x in -40..=40 {
        for y in -40..=40 {
            assert!(!terrain.blocked([x, y]));
        }
    }
    for cell in [[i64::MAX, i64::MIN], [9_000_000_000, -8_000_000_000]] {
        assert!(!terrain.blocked(cell));
    }
}

#[test]
fn canvas_closed_batches_keep_ink_at_origin_in_all_motion_modes_without_missions() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = mode_app(Mode::Canvas);
        app.world_mut().resource_mut::<Preferences>().motion = mode;
        start_recording(&mut app);
        for key in [KeyCode::KeyL, KeyCode::KeyK, KeyCode::KeyH, KeyCode::KeyJ] {
            tap(&mut app, &[key]);
        }
        finish_recording(&mut app);
        for _ in 0..100 {
            advance(&mut app, 0.02);
            if !app.world().resource::<Motion>().replaying() {
                break;
            }
        }
        let motion = app.world().resource::<Motion>();
        assert!(!motion.replaying());
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 1);
        let trace = motion.ink.segments([0, 0], [-2, 2, -2, 2]);
        for segment in [
            (Vec2::ZERO, Vec2::X),
            (Vec2::X, Vec2::ONE),
            (Vec2::Y, Vec2::ONE),
            (Vec2::ZERO, Vec2::Y),
        ] {
            assert!(trace.contains(&segment), "missing {segment:?}: {trace:?}");
        }
        // Live half-cell moves may also return to the origin without exiting.
        tap(&mut app, &[KeyCode::KeyF]);
        tap(&mut app, &[KeyCode::KeyL]);
        assert_eq!(
            app.world().resource::<Motion>().exact_position().half,
            [1, 0]
        );
        tap(&mut app, &[KeyCode::KeyF]);
        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(
            app.world().resource::<Motion>().exact_position().half,
            [0, 0]
        );
        assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
        let mission = app.world().resource::<Mission>();
        assert_eq!(mission.elapsed, 0.0);
        assert_eq!(mission.completed, 0);
        assert!(mission.last_landing.is_none());
    }
}

#[test]
fn return_requires_a_continuous_fresh_second_and_shows_progress() {
    let mut app = mode_app(Mode::Canvas);
    press_escape(&mut app);
    for _ in 0..3 {
        advance(&mut app, 0.25);
    }
    let game = app.world().resource::<Game>();
    assert_eq!(game.mode, Mode::Canvas);
    assert_eq!(game.action_hint(HeldAction::Hub), "esc / hold to hub  75%");
    release_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    assert_clean(&app);
}

#[test]
fn focus_modifiers_interrupt_and_stalls_cancel_return_until_a_fresh_press() {
    for cancel in 0..5 {
        let mut app = mode_app(Mode::Canvas);
        press_escape(&mut app);
        advance(&mut app, 0.25);
        match cancel {
            0 => window_mut(&mut app).focused = false,
            1 => app
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::SuperLeft),
            2 => app
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::ControlLeft),
            3 => app
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyC),
            _ => {}
        }
        advance(&mut app, if cancel == 4 { 0.3 } else { 0.0 });
        window_mut(&mut app).focused = true;
        for key in [KeyCode::SuperLeft, KeyCode::ControlLeft, KeyCode::KeyC] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        hold_second(&mut app);
        assert_eq!(
            app.world().resource::<Game>().mode,
            Mode::Canvas,
            "case {cancel}"
        );
        release_escape(&mut app);
        press_escape(&mut app);
        hold_second(&mut app);
        assert_eq!(
            app.world().resource::<Game>().mode,
            Mode::Hub,
            "case {cancel}"
        );
    }
}

#[test]
fn entering_canvas_with_escape_already_held_does_not_arm_a_return() {
    let mut app = mode_app(Mode::Hub);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    press_escape(&mut app);
    tap(&mut app, &[KeyCode::KeyA]);
    tap(&mut app, &[KeyCode::KeyJ]);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    // Repeated press reports while physically down must not arm it either.
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    release_escape(&mut app);
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
}

#[test]
fn canvas_fullmap_keeps_unbounded_follow_inspect_and_keyboard_return() {
    let mut app = mode_app(Mode::Canvas);
    app.add_systems(Update, fullmap::reconcile.after(crate::game::update));
    {
        let mut prefs = app.world_mut().resource_mut::<Preferences>();
        prefs.motion = MotionMode::None;
        prefs.minimap_size = 3;
    }
    advance(&mut app, 0.0);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Equal);
    advance(&mut app, 0.0);
    hold_second(&mut app);
    assert!(app.world().resource::<MapState>().active);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Equal);
    advance(&mut app, 0.0);
    let projection = |app: &App| {
        let context = fullmap::context(
            Some(app.world().resource::<Game>()),
            Some(app.world().resource::<Levels>()),
            app.world().resource::<Motion>(),
            Vec2::new(960.0, 640.0),
            true,
            0.0,
        );
        app.world()
            .resource::<MapState>()
            .projection(context)
            .unwrap()
    };
    let initial = projection(&app);
    assert!(initial.dimensions.is_none());
    assert_eq!(initial.pitch, 16.0);
    tap(&mut app, &[KeyCode::Backslash]);
    tap(&mut app, &[KeyCode::ArrowRight]);
    let inspect = projection(&app);
    assert_ne!(initial.center_point(), inspect.center_point());
    tap(&mut app, &[KeyCode::KeyL]);
    assert_eq!(projection(&app), inspect);
    tap(&mut app, &[KeyCode::Equal]);
    assert!(projection(&app).pitch > inspect.pitch);
    tap(&mut app, &[KeyCode::Backslash]);
    assert_eq!(app.world().resource::<MapState>().framing, Framing::Follow);
    assert_eq!(projection(&app).center_point().cell, [1, 0]);
    tap(&mut app, &[KeyCode::Escape]);
    assert!(!app.world().resource::<MapState>().active);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    assert!(!app.world().resource::<MapState>().active);
    assert_clean(&app);
}

#[test]
fn held_escape_is_inert_in_hub_and_journey() {
    for mode in [Mode::Hub, Mode::Journey] {
        let mut app = mode_app(mode);
        press_escape(&mut app);
        hold_second(&mut app);
        assert_eq!(app.world().resource::<Game>().mode, mode);
    }
}

#[test]
fn return_cancels_recording_and_clears_both_maps_without_restoring_old_canvas() {
    let mut app = mode_app(Mode::Canvas);
    app.add_systems(Update, fullmap::reconcile.after(crate::game::update));
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    tap(&mut app, &[KeyCode::KeyL]);
    start_recording(&mut app);
    tap(&mut app, &[KeyCode::KeyK]);
    {
        let mut map = app.world_mut().resource_mut::<MapState>();
        map.active = true;
        map.framing = Framing::Inspect;
    }
    tap(&mut app, &[KeyCode::Tab]);
    tap(&mut app, &[KeyCode::Escape]);
    assert!(app.world().resource::<Motion>().recording());
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    assert_clean(&app);
    assert!(!app.world().resource::<MapState>().active);
    assert!(app.world().resource::<Preferences>().controls_hidden);
    assert_eq!(
        app.world().resource::<Preferences>().motion,
        MotionMode::None
    );
    enter(&mut app, Mode::Canvas);
    advance(&mut app, 0.0);
    assert_clean(&app);
    assert_eq!(app.world().resource::<MapState>().framing, Framing::Follow);
    // A hold retained across scene re-entry cannot immediately exit again.
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
}

#[test]
fn return_remains_live_during_huge_private_none_work_and_queued_clipboard_input() {
    let mut app = mode_app(Mode::Canvas);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    app.world_mut()
        .resource_mut::<TextBuffer>()
        .paste("gddgddgfglggggllllllllllllllll");
    // Build genuinely huge nested work directly, preserving the real queue to
    // exercise the early clipboard-input return in drive on every hold frame.
    {
        let mut m = app.world_mut().resource_mut::<Motion>();
        m.hold_input(true, true);
        m.tick_mode(
            0.0,
            &[],
            [false; 4],
            true,
            MotionMode::None,
            Vec2::splat(1000.0),
        );
        for _ in 0..4 {
            m.add_speed(998);
            m.cycle_input(true, false, Vec::new());
            m.tick_mode(
                0.0,
                &[],
                [false; 4],
                true,
                MotionMode::None,
                Vec2::splat(1000.0),
            );
        }
        m.tick_mode(
            0.0,
            &[Direction::Right],
            [false; 4],
            true,
            MotionMode::None,
            Vec2::splat(1000.0),
        );
        m.hold_input(false, false);
        m.tick_mode(
            0.0,
            &[],
            [false; 4],
            true,
            MotionMode::None,
            Vec2::splat(1000.0),
        );
        assert!(m.replaying());
        assert_eq!(m.ink.revision(), 0);
    }
    assert!(app.world().resource::<TextBuffer>().pending());
    press_escape(&mut app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    assert_clean(&app);
    assert!(!app.world().resource::<TextBuffer>().pending());
    hold_second(&mut app);
    assert_clean(&app);
}
