use super::*;
use crate::{
    game::HeldAction,
    tests::{advance, finish_recording, start_recording, tap, window_mut},
};

fn app(mode: MotionMode, budget: u64) -> App {
    let mut app = tests::input_app();
    let levels = Levels(
        (0..2)
            .map(|i| {
                level::Level::parse(
                    &serde_json::json!({
                        "id": format!("return-{i}"), "name": "Held return", "order": i,
                        "max_moves": budget, "map": ["..S......T"]
                    })
                    .to_string(),
                )
                .unwrap()
            })
            .collect(),
    );
    let mut game = Game::new(DEFAULT_SEED);
    let mut motion = Motion::default();
    let mut mission = Mission::fixed([0, 0]);
    game.enter(Mode::Level(0), &levels, &mut motion, &mut mission);
    app.insert_resource(levels)
        .insert_resource(game)
        .insert_resource(motion)
        .insert_resource(mission)
        .add_systems(
            Update,
            (game::update, minimap::fullmap::reconcile)
                .chain()
                .after(drive),
        );
    let mut prefs = app.world_mut().resource_mut::<Preferences>();
    prefs.motion = mode;
    prefs.minimap_size = 3;
    prefs.muted = true;
    advance(&mut app, 0.0);
    app
}

fn press(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(key);
    advance(app, 0.0);
}

fn release(app: &mut App, key: KeyCode) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(key);
    advance(app, 0.0);
}

fn hold_second(app: &mut App) {
    for _ in 0..4 {
        advance(app, 0.25);
    }
}

#[test]
fn starting_cell_is_ordinary_for_live_half_cell_and_recorded_landings_in_every_motion_mode() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let mut app = app(mode, 64);
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyH]);
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyH]);
        finish_recording(&mut app);
        for _ in 0..4 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        for key in [KeyCode::KeyL, KeyCode::KeyH] {
            tap(&mut app, &[KeyCode::KeyF]);
            tap(&mut app, &[key]);
        }
        assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
        assert!(!app.world().resource::<Game>().transitioning());
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position(), world::Position::whole([0, 0]));
        assert_eq!(motion.moves(), 5);
        assert!(motion.ink.segments([0, 0], [-3, 3, -3, 3]).len() > 1);
    }
}

#[test]
fn fresh_escape_hold_returns_to_hub_after_dismissing_the_fullmap_if_open() {
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        for fullmap in [false, true] {
            for state in 0..3 {
                let mut app = app(mode, 64);
                tap(&mut app, &[KeyCode::KeyL]);
                if state != 0 {
                    start_recording(&mut app);
                    for _ in 0..16 {
                        tap(&mut app, &[KeyCode::KeyL]);
                        tap(&mut app, &[KeyCode::KeyH]);
                    }
                    if state == 2 {
                        finish_recording(&mut app);
                    }
                }
                app.world_mut().resource_mut::<map_view::MapState>().active = fullmap;
                app.world_mut()
                    .resource_mut::<Preferences>()
                    .controls_hidden = state == 1;
                app.world_mut()
                    .resource_mut::<buffer::TextBuffer>()
                    .paste(&"a".repeat(100_000));
                if fullmap {
                    press(&mut app, KeyCode::Escape);
                    assert!(!app.world().resource::<map_view::MapState>().active);
                    hold_second(&mut app);
                    let game = app.world().resource::<Game>();
                    assert_eq!(game.mode, Mode::Level(0));
                    assert!(!game.action_active(HeldAction::Hub));
                    release(&mut app, KeyCode::Escape);
                }
                press(&mut app, KeyCode::Escape);
                for _ in 0..3 {
                    advance(&mut app, 0.25);
                }
                assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
                assert_eq!(
                    app.world().resource::<Game>().action_hint(HeldAction::Hub),
                    "esc / hold to hub  75%"
                );
                advance(&mut app, 0.25);
                assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
                let motion = app.world().resource::<Motion>();
                assert_eq!(motion.cell, [0, 0]);
                assert_eq!(motion.moves(), 0);
                assert!(!motion.recording() && !motion.replaying() && !motion.moving());
                assert_eq!(
                    motion.ink.segments([0, 0], [-5, 5, -5, 5]),
                    vec![(Vec2::ZERO, Vec2::ZERO)]
                );
                assert!(!app.world().resource::<buffer::TextBuffer>().pending());
                assert!(!app.world().resource::<DirectionChords>().pending());
                assert!(app.world().resource::<Pointer>().captured.is_none());
                assert!(!app.world().resource::<map_view::MapState>().active);
                let prefs = app.world().resource::<Preferences>();
                assert_eq!(prefs.motion, mode);
                assert_eq!(prefs.minimap_size, 3);
                assert!(prefs.muted);
                assert_eq!(prefs.controls_hidden, state == 1);
                hold_second(&mut app);
                assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
                assert_eq!(app.world().resource::<Motion>().moves(), 0);
            }
        }
    }
}

#[test]
fn release_focus_modifiers_c_and_stalls_cancel_levels_return_until_a_fresh_press() {
    for cancel in 0..6 {
        let mut app = app(MotionMode::None, 64);
        press(&mut app, KeyCode::Escape);
        advance(&mut app, 0.25);
        match cancel {
            0 => release(&mut app, KeyCode::Escape),
            1 => window_mut(&mut app).focused = false,
            2 => press(&mut app, KeyCode::SuperLeft),
            3 => press(&mut app, KeyCode::ControlLeft),
            4 => press(&mut app, KeyCode::KeyC),
            _ => advance(&mut app, 0.3),
        }
        advance(&mut app, 0.0);
        window_mut(&mut app).focused = true;
        for key in [KeyCode::SuperLeft, KeyCode::ControlLeft, KeyCode::KeyC] {
            release(&mut app, key);
        }
        hold_second(&mut app);
        assert_eq!(
            app.world().resource::<Game>().mode,
            Mode::Level(0),
            "cancel {cancel}"
        );
        release(&mut app, KeyCode::Escape);
        press(&mut app, KeyCode::Escape);
        hold_second(&mut app);
        assert_eq!(
            app.world().resource::<Game>().mode,
            Mode::Hub,
            "fresh press after {cancel}"
        );
    }
}

#[test]
fn entering_levels_with_escape_already_held_requires_release_and_a_new_press() {
    let mut app = tests::mode_app(Mode::Hub);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    press(&mut app, KeyCode::Escape);
    tap(&mut app, &[KeyCode::KeyA]);
    tap(&mut app, &[KeyCode::KeyL]);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
    hold_second(&mut app);
    press(&mut app, KeyCode::Escape);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
    release(&mut app, KeyCode::Escape);
    press(&mut app, KeyCode::Escape);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
}

#[test]
fn retry_and_advance_cancel_hold_progress_without_rearming_the_held_escape() {
    for retry in [false, true] {
        let mut app = app(MotionMode::None, if retry { 1 } else { 64 });
        press(&mut app, KeyCode::Escape);
        advance(&mut app, 0.25);
        if !retry {
            app.world_mut().resource_mut::<Motion>().add_speed(6);
        }
        tap(&mut app, &[KeyCode::KeyL]);
        assert!(app.world().resource::<Game>().transitioning());
        assert_eq!(
            app.world().resource::<Game>().action_hint(HeldAction::Hub),
            "esc / hold to hub"
        );
        for _ in 0..4 {
            advance(&mut app, 0.2);
        }
        let expected = Mode::Level(usize::from(!retry));
        assert_eq!(app.world().resource::<Game>().mode, expected);
        hold_second(&mut app);
        assert_eq!(app.world().resource::<Game>().mode, expected);
        assert_eq!(
            app.world().resource::<Game>().action_hint(HeldAction::Hub),
            "esc / hold to hub"
        );
        release(&mut app, KeyCode::Escape);
        press(&mut app, KeyCode::Escape);
        hold_second(&mut app);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    }
}
