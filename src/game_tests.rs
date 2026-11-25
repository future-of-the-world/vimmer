//! Pure lifecycle regressions against the real movement and shipped maps.
use super::*;
use crate::{
    level::Level,
    motion::{Direction, STEP_SECONDS},
    world::DEFAULT_SEED,
};
use std::path::Path;

const VIEW: Vec2 = Vec2::new(960.0, 640.0);
const NONE: [bool; 4] = [false; 4];

fn catalog() -> Levels {
    Levels::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/levels")).unwrap()
}

fn fixture(mode: Mode, levels: &Levels) -> (Game, Motion, Mission) {
    let mut game = Game::new(DEFAULT_SEED);
    let mut motion = Motion::default();
    let mut mission = Mission::fixed([0, 0]);
    game.enter(mode, levels, &mut motion, &mut mission);
    (game, motion, mission)
}

fn tick(
    game: &mut Game,
    levels: &Levels,
    motion: &mut Motion,
    mission: &mut Mission,
    dt: f32,
    presses: &[Direction],
    reduced: bool,
) {
    motion.tick(dt, presses, NONE, true, reduced, VIEW);
    game.tick(f64::from(dt), levels, motion, mission);
}

#[test]
fn palette_only_never_enters_other_modes_and_escape_does_not_block_clear() {
    let levels = catalog();
    let mut game = Game::palette_only(DEFAULT_SEED);
    let mut motion = Motion::default();
    let mut mission = Mission::fixed(HUB_ENTRY);
    assert_eq!(game.mode, Mode::Palette);
    game.enter(game.mode, &levels, &mut motion, &mut mission);
    let revision = game.revision;

    for mode in [Mode::Hub, Mode::Journey, Mode::Level(0)] {
        game.enter(mode, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Palette);
        assert_eq!(game.revision, revision);
    }
    assert!(!game.can_return_to_hub());
    assert!(game.action_hint(HeldAction::Hub).is_empty());

    assert_eq!(
        game.hold_actions(0.0, [true, false], [true, false], true),
        None
    );
    for _ in 0..5 {
        assert_eq!(
            game.hold_actions(0.25, [true, false], [false; 2], true),
            None
        );
    }
    assert_eq!(
        game.hold_actions(0.0, [true, true], [false, true], true),
        None
    );
    for _ in 0..3 {
        assert_eq!(
            game.hold_actions(0.25, [true, true], [false; 2], true),
            None
        );
    }
    assert_eq!(
        game.hold_actions(0.25, [true, true], [false; 2], true),
        Some(HeldAction::Clear)
    );
}

fn assert_clean_spawn_trace(motion: &Motion) {
    assert_eq!(motion.cell, HUB_ENTRY);
    assert_eq!(motion.ink.revision(), 0);
    assert_eq!(
        motion.ink.segments(HUB_ENTRY, [-5, 5, -5, 5]),
        vec![(Vec2::ZERO, Vec2::ZERO)]
    );
    assert!(!motion.moving() && !motion.recording() && !motion.replaying());
}

#[test]
fn automatic_retries_keep_failed_ink_for_the_notice_then_clear_the_new_attempt() {
    use crate::motion::MotionMode;
    let levels = return_catalog(1);
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.tick_mode(0.0, &[Direction::Right], NONE, true, mode, VIEW);
        game.tick(0.0, &levels, &mut motion, &mut mission);
        if !game.transitioning() {
            motion.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
            game.tick(f64::from(STEP_SECONDS), &levels, &mut motion, &mut mission);
        }
        assert!(game.notice.starts_with("Move limit"));
        assert!(motion.ink.revision() > 0);
        let ink = motion.ink.segments(HUB_ENTRY, [-5, 5, -5, 5]);
        game.tick(TRANSITION_SECONDS * 0.5, &levels, &mut motion, &mut mission);
        assert_eq!(motion.ink.segments(HUB_ENTRY, [-5, 5, -5, 5]), ink);
        game.tick(TRANSITION_SECONDS, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
        assert_clean_spawn_trace(&motion);
    }
}

#[test]
fn advancing_to_a_previously_visited_level_does_not_restore_its_old_trace() {
    use crate::motion::MotionMode;
    let levels = catalog();
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(1), &levels);
        motion.ink.record([0, 0], [0, 2]);
        game.enter(Mode::Level(0), &levels, &mut motion, &mut mission);
        motion.add_speed(3); // The first shipped level ends four cells right.
        motion.tick_mode(0.0, &[Direction::Right], NONE, true, mode, VIEW);
        game.tick(0.0, &levels, &mut motion, &mut mission);
        if !game.transitioning() {
            motion.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
            game.tick(f64::from(STEP_SECONDS), &levels, &mut motion, &mut mission);
        }
        assert!(game.notice.starts_with("Complete"));
        assert!(motion.ink.revision() > 0);
        game.tick(
            TRANSITION_SECONDS + 0.01,
            &levels,
            &mut motion,
            &mut mission,
        );
        assert_eq!(game.mode, Mode::Level(1));
        assert_clean_spawn_trace(&motion);
    }
}

#[test]
fn journey_missions_keep_the_current_visits_ink_but_reentry_starts_clean() {
    use crate::motion::MotionMode;
    let levels = catalog();
    for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Journey, &levels);
        let revision = game.revision;
        for target in [[1, 0], [2, 0]] {
            mission.target = target;
            motion.tick_mode(0.0, &[Direction::Right], NONE, true, mode, VIEW);
            game.tick(0.0, &levels, &mut motion, &mut mission);
            if mode == MotionMode::Full {
                motion.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
                game.tick(f64::from(STEP_SECONDS), &levels, &mut motion, &mut mission);
            } else if motion.moving() {
                motion.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
            }
            assert_eq!(game.mode, Mode::Journey);
            assert_eq!(game.revision, revision);
            assert_eq!(mission.completed, target[0] as u64);
            assert_eq!(motion.ink.revision(), target[0] as u64);
            assert!(
                motion
                    .ink
                    .segments(HUB_ENTRY, [-5, 5, -5, 5])
                    .contains(&(Vec2::ZERO, Vec2::X))
            );
        }
        game.enter(Mode::Hub, &levels, &mut motion, &mut mission);
        assert_clean_spawn_trace(&motion);
        motion.ink.record([0, 0], [0, 2]);
        game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
        assert_clean_spawn_trace(&motion);
    }
}

#[test]
fn scene_entry_cancels_private_none_work_without_reviving_its_trace() {
    use crate::motion::MotionMode;
    let levels = catalog();
    let (mut game, mut motion, mut mission) = fixture(Mode::Journey, &levels);
    motion.ink.record([0, 0], [0, 1]);
    motion.hold_input(true, true);
    motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
    for count in [3, 999] {
        motion.add_speed(count - 1);
        motion.cycle_input(true, false, Vec::new());
        motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
    }
    motion.tick_mode(0.0, &[Direction::Right], NONE, true, MotionMode::None, VIEW);
    motion.hold_input(false, false);
    motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
    assert!(motion.replaying());
    assert_eq!(motion.ink.revision(), 1);
    game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
    for _ in 0..5 {
        motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
        assert_clean_spawn_trace(&motion);
    }
}

#[test]
fn fractional_landings_do_not_activate_the_hub_but_two_half_moves_can_return_exactly() {
    let levels = catalog();
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Journey, &levels);
        motion.subtract_half();
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        assert_eq!(motion.exact_position().axis_label(0), "0.5");
        assert_eq!(game.mode, Mode::Journey);
        motion.subtract_half();
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Left,
            reduced,
        );
        assert_eq!(game.mode, Mode::Hub);
        assert_eq!(motion.moves(), 0);
    }
}

#[test]
fn a_final_allowed_fractional_landing_retries_the_level_without_extra_input() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"half","name":"Half","order":0,"max_moves":1,"map":["S..T"]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.subtract_half();
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        assert_eq!(motion.exact_position().axis_label(0), "0.5");
        assert_eq!(mission.completed, 0);
        assert!(game.notice.starts_with("Move limit"));
        game.tick(
            TRANSITION_SECONDS + 0.01,
            &levels,
            &mut motion,
            &mut mission,
        );
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
        assert_eq!(motion.exact_position().axis_label(0), "0");
        assert_eq!(motion.distance_label(), "1");
    }
}

#[test]
fn hub_selects_only_an_exact_landing_and_clears_the_selection_move() {
    let levels = catalog();
    // The horizontal hub lane extends beyond the remaining Levels portal.
    // Palette sits at the southern floor edge, so it cannot be crossed here.
    for (direction, selected) in [(Direction::Right, Mode::Level(0))] {
        for reduced in [false, true] {
            let (mut game, mut motion, mut mission) = fixture(Mode::Hub, &levels);
            motion.add_speed(2); // Cross the portal, ending beyond it.
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[direction],
                reduced,
            );
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                STEP_SECONDS,
                &[],
                reduced,
            );
            assert_eq!(game.mode, Mode::Hub);
            let back = if direction == Direction::Right {
                Direction::Left
            } else {
                Direction::Up
            };
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[back],
                reduced,
            );
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                STEP_SECONDS,
                &[],
                reduced,
            );
            assert_eq!(game.mode, selected);
            assert_eq!(motion.moves(), 0);
            assert_eq!(motion.cell, [0, 0]);
            assert_eq!(motion.cycle_repeats(), 1);
        }
    }
}

#[test]
fn former_journey_entry_is_plain_hub_floor() {
    let levels = catalog();
    assert!(PORTALS.iter().all(|(mode, _, _)| *mode != Mode::Journey));
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Hub, &levels);
        for _ in 0..2 {
            move_once(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                Direction::Left,
                reduced,
            );
        }
        assert_eq!(motion.cell, JOURNEY_PORTAL);
        assert_eq!(game.mode, Mode::Hub);
    }
}

fn move_once(
    game: &mut Game,
    levels: &Levels,
    motion: &mut Motion,
    mission: &mut Mission,
    direction: Direction,
    reduced: bool,
) {
    tick(game, levels, motion, mission, 0.0, &[direction], reduced);
    tick(game, levels, motion, mission, STEP_SECONDS, &[], reduced);
}

fn return_catalog(max_moves: u64) -> Levels {
    Levels(vec![
        Level::parse(
            &serde_json::json!({
                "id": "return", "name": "Return", "order": 0,
                "max_moves": max_moves, "map": ["..S....T"]
            })
            .to_string(),
        )
        .unwrap(),
    ])
}

#[test]
fn return_entry_requires_an_actual_exact_landing_not_spawn_idle_or_crossing() {
    let levels = return_catalog(4);
    for mode in [Mode::Journey, Mode::Level(0)] {
        for reduced in [false, true] {
            let (mut game, mut motion, mut mission) = fixture(mode, &levels);
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                STEP_SECONDS,
                &[],
                reduced,
            );
            assert_eq!(game.mode, mode, "spawning at the entry must not return");
            // Fully blocked level attempt at S also emits no landing.
            if matches!(mode, Mode::Level(_)) {
                move_once(
                    &mut game,
                    &levels,
                    &mut motion,
                    &mut mission,
                    Direction::Up,
                    reduced,
                );
                assert_eq!(game.mode, mode);
                assert_eq!(motion.moves(), 0);
            }
            move_once(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                Direction::Right,
                reduced,
            );
            motion.add_speed(1);
            move_once(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                Direction::Left,
                reduced,
            );
            assert_eq!(motion.cell, [-1, 0]);
            assert_eq!(game.mode, mode, "boosting across the entry must not return");
            move_once(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                Direction::Right,
                reduced,
            );
            if matches!(mode, Mode::Level(_)) {
                assert_eq!(game.mode, mode, "the starting cell is no longer a portal");
                assert_eq!(motion.cell, HUB_ENTRY);
                assert_eq!(motion.moves(), 3);
                assert!(!game.transitioning());
                continue;
            }
            assert_eq!(game.mode, Mode::Hub);
            assert!(game.notice.starts_with("Back at hub"));
            assert_eq!(motion.cell, [0, 0]);
            assert_eq!(motion.moves(), 0);
            assert_eq!(motion.cycle_repeats(), 1);
            assert!(!motion.recording() && !motion.replaying() && !motion.moving());
            assert!(motion.landings().is_empty());
            assert_eq!(mission.target, JOURNEY_PORTAL);
        }
    }
}

#[test]
fn only_the_complete_batch_endpoint_can_return_to_hub() {
    let levels = return_catalog(2);
    for mode in [Mode::Journey, Mode::Level(0)] {
        for reduced in [false, true] {
            let (mut game, mut motion, mut mission) = fixture(mode, &levels);
            motion.hold_input(true, true);
            for direction in [Direction::Right, Direction::Left, Direction::Right] {
                tick(
                    &mut game,
                    &levels,
                    &mut motion,
                    &mut mission,
                    0.0,
                    &[direction],
                    reduced,
                );
                assert_eq!(game.mode, mode, "recording on S must not return");
            }
            motion.hold_input(false, false);
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[],
                reduced,
            );
            for _ in 0..4 {
                tick(
                    &mut game,
                    &levels,
                    &mut motion,
                    &mut mission,
                    STEP_SECONDS,
                    &[],
                    reduced,
                );
                assert_eq!(
                    game.mode, mode,
                    "an intermediate batch landing at S must not return"
                );
            }
            assert_eq!(motion.cell, [1, 0]);
            assert_eq!(motion.moves(), 1);
            motion.hold_input(true, true);
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[Direction::Left],
                reduced,
            );
            motion.hold_input(false, false);
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[],
                reduced,
            );
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                STEP_SECONDS,
                &[],
                reduced,
            );
            if mode == Mode::Journey {
                assert_eq!(game.mode, Mode::Hub, "Journey's final batch may return");
            } else {
                assert_eq!(game.mode, mode);
                assert_eq!(motion.moves(), 2);
                assert!(game.notice.starts_with("Move limit"));
                game.tick(1.0, &levels, &mut motion, &mut mission);
                assert_eq!(game.mode, mode);
                assert_eq!(game.attempt, 2, "a spent origin landing retries normally");
            }
        }
    }
}

#[test]
fn boosted_move_clipped_at_the_start_cell_spends_its_budget_and_retries() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"edge","name":"Edge","order":0,"max_moves":2,"map":["S...T"]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        motion.add_speed(8);
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Left,
            reduced,
        );
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(motion.cell, HUB_ENTRY);
        assert!(game.notice.starts_with("Move limit"));
        game.tick(1.0, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
    }
}

#[test]
fn final_allowed_origin_landing_retries_even_with_a_queued_over_budget_repeat() {
    let levels = return_catalog(2);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        let left = [true, false, false, false];
        motion.tick(0.0, &[Direction::Left], left, true, reduced, VIEW);
        if !reduced {
            motion.tick(0.01, &[Direction::Left], left, true, reduced, VIEW);
            motion.tick(STEP_SECONDS, &[], left, true, reduced, VIEW);
            assert!(motion.limit_exceeded());
        }
        assert!(motion.landings().contains(&HUB_ENTRY));
        game.tick(0.0, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Level(0));
        assert!(game.notice.starts_with("Move limit"));
        game.tick(1.0, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
        assert!(!motion.limit_exceeded());
    }
}

#[test]
fn exhausted_budget_retries_automatically_and_retry_spawn_is_not_a_return() {
    let levels = return_catalog(1);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        // No additional movement is needed to trigger the retry.
        assert!(game.notice.starts_with("Move limit"));
        assert_eq!(motion.cell, [1, 0]);
        game.tick(1.0, &levels, &mut motion, &mut mission);
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            STEP_SECONDS,
            &[],
            reduced,
        );
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
        assert_eq!(motion.cell, HUB_ENTRY);
    }
}

#[test]
fn last_allowed_move_retries_without_extra_input_but_blocked_attempts_do_not() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"budget","name":"Budget","order":0,"max_moves":2,"map":["S...T"]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Up,
            reduced,
        );
        assert_eq!(motion.moves(), 0);
        assert!(!game.transitioning());
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        assert_eq!(motion.moves(), 1);
        assert!(!game.transitioning());
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Up,
            reduced,
        );
        assert_eq!(motion.moves(), 1);
        assert!(!game.transitioning());
        move_once(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            Direction::Right,
            reduced,
        );
        assert!(game.notice.starts_with("Move limit"));
        assert_eq!(motion.moves(), 2);
        assert_eq!(motion.cell, [2, 0]);
        assert!(
            !motion.limit_exceeded(),
            "no over-budget input was attempted"
        );
        motion.add_speed(5);
        game.tick(1.0, &levels, &mut motion, &mut mission);
        assert_eq!(game.mode, Mode::Level(0));
        assert_eq!(game.attempt, 2);
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.cycle_repeats(), 1);
        assert!(!motion.recording());
        assert!(!motion.replaying());
        assert_eq!(mission.target, levels.0[0].target);
    }
}

#[test]
fn failed_last_batch_retries_only_at_its_complete_endpoint() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"budget","name":"Budget","order":0,"max_moves":1,"map":["S...T"]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.hold_input(true, true);
        for _ in 0..2 {
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[Direction::Right],
                reduced,
            );
        }
        assert!(!game.transitioning());
        assert_eq!(motion.moves(), 0);
        motion.hold_input(false, false);
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            0.0,
            &[],
            reduced,
        );
        assert_eq!(motion.moves(), 1);
        assert!(
            !game.transitioning(),
            "first batch segment must not fail the attempt"
        );
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            STEP_SECONDS,
            &[],
            reduced,
        );
        if !reduced {
            assert!(!game.transitioning(), "last segment has not landed yet");
        }
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            STEP_SECONDS,
            &[],
            reduced,
        );
        assert!(game.notice.starts_with("Move limit"));
        assert_eq!(motion.moves(), 1);
        assert_eq!(motion.cell, [2, 0]);
        assert!(!motion.moving());
    }
}

#[test]
fn a_spent_batch_canceled_by_focus_loss_retries_without_an_extra_move() {
    let levels = return_catalog(1);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.hold_input(true, true);
        for _ in 0..2 {
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[Direction::Right],
                reduced,
            );
        }
        motion.hold_input(false, false);
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            0.0,
            &[],
            reduced,
        );
        assert_eq!(motion.moves(), 1);
        assert!(!game.transitioning());
        motion.tick(0.0, &[], NONE, false, reduced, VIEW);
        assert!(
            motion.landings().is_empty(),
            "cancellation is not a complete batch endpoint"
        );
        assert!(!motion.moving() && !motion.replaying());
        game.tick(0.0, &levels, &mut motion, &mut mission);
        assert!(game.notice.starts_with("Move limit"));
    }
}

#[test]
fn every_shipped_level_can_be_finished_in_one_hold_batch_and_progresses_to_hub() {
    let levels = catalog();
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        for (index, level) in levels.0.iter().enumerate() {
            assert_eq!(game.mode, Mode::Level(index));
            let route = level.terrain.route([0, 0], level.target, 64).unwrap();
            let length = route.len();
            assert!(length <= 1024, "{} needs more than one batch", level.id);
            motion.hold_input(true, true);
            let mut cursor = [0, 0];
            for next in route {
                let delta = crate::world::relative(next, cursor);
                let direction = Direction::ALL
                    .into_iter()
                    .find(|d| d.delta() == delta)
                    .unwrap();
                tick(
                    &mut game,
                    &levels,
                    &mut motion,
                    &mut mission,
                    0.0,
                    &[direction],
                    reduced,
                );
                assert!(!game.transitioning());
                cursor = next;
            }
            assert_eq!(motion.moves(), 0);
            assert_eq!(motion.cell, [0, 0]);
            motion.hold_input(false, false);
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                0.0,
                &[],
                reduced,
            );
            for _ in 0..=length {
                if game.transitioning() {
                    break;
                }
                tick(
                    &mut game,
                    &levels,
                    &mut motion,
                    &mut mission,
                    STEP_SECONDS,
                    &[],
                    reduced,
                );
            }
            assert!(
                game.notice.starts_with("Complete"),
                "{}: {}",
                level.id,
                game.notice
            );
            assert_eq!(motion.moves(), 1);
            assert_eq!(game.attempt, 1);
            assert_eq!(motion.position_cell(), level.target);
            game.tick(1.0, &levels, &mut motion, &mut mission);
        }
        assert_eq!(game.mode, Mode::Hub);
        assert!(game.notice.starts_with("All levels complete"));
    }
}

#[test]
fn intermediate_batch_targets_do_not_complete_a_level() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"line","name":"Line","order":0,"max_moves":1,"map":["S.T."]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.hold_input(true, true);
        motion.add_speed(1);
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            0.0,
            &[Direction::Right],
            reduced,
        );
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            0.0,
            &[Direction::Right],
            reduced,
        );
        motion.hold_input(false, false);
        tick(
            &mut game,
            &levels,
            &mut motion,
            &mut mission,
            0.0,
            &[],
            reduced,
        );
        for _ in 0..3 {
            tick(
                &mut game,
                &levels,
                &mut motion,
                &mut mission,
                STEP_SECONDS,
                &[],
                reduced,
            );
        }
        assert_eq!(motion.cell, [3, 0]);
        assert_eq!(motion.moves(), 1);
        assert!(game.notice.starts_with("Move limit"));
        assert_eq!(mission.completed, 0);
    }
}

#[test]
fn final_allowed_landing_wins_without_a_follow_up_held_move() {
    let levels = Levels(vec![
        Level::parse(r#"{"id":"line","name":"Line","order":0,"max_moves":1,"map":["S.T."]}"#)
            .unwrap(),
    ]);
    for reduced in [false, true] {
        let (mut game, mut motion, mut mission) = fixture(Mode::Level(0), &levels);
        motion.add_speed(1);
        let right = [false, false, false, true];
        motion.tick(0.0, &[Direction::Right], right, true, reduced, VIEW);
        if !reduced {
            motion.tick(0.01, &[Direction::Right], right, true, reduced, VIEW);
            motion.tick(STEP_SECONDS, &[], right, true, reduced, VIEW);
        }
        game.tick(0.0, &levels, &mut motion, &mut mission);
        assert!(game.notice.starts_with("Complete"));
        assert_eq!(motion.moves(), 1);
        assert!(!motion.limit_exceeded());
    }
}
