//! Bounded in-app hub/level smoke: uses the same G toggle and direction admission as play.
use crate::{
    Capture, KEY_CODES,
    game::{Game, HUB_ENTRY, LEVELS_PORTAL, Mode},
    input::DirectionChords,
    level::Levels,
    mission::Mission,
    motion::{Direction, Motion},
    world::{offset, relative},
};
use bevy::prelude::*;

pub fn drive(
    capture: &mut Capture,
    keys: &mut ButtonInput<KeyCode>,
    motion: &Motion,
    mission: &Mission,
    chords: &DirectionChords,
    game: &Game,
    levels: &Levels,
) {
    if game.transitioning() {
        if capture.level_retry == 1 && game.notice.starts_with("Move limit") {
            assert_eq!(motion.moves(), 1);
            return;
        }
        assert!(
            game.notice.starts_with("Complete"),
            "level smoke unexpectedly retried: {}",
            game.notice
        );
        assert_eq!(
            motion.moves(),
            1,
            "level smoke must solve each level in one batch"
        );
        return;
    }
    if capture.frame < 30 || motion.moving() || motion.replaying() {
        return;
    }
    if game.mode == Mode::Hub && capture.levels_seen > 0 {
        assert_eq!(capture.levels_seen, levels.0.len());
        capture.settled_frames += 1;
        return;
    }
    // Deliberately fail the first level once, then send no further input until
    // its automatic restart. The full pack is solved normally after that.
    if game.mode == Mode::Level(0) && capture.level_retry < 2 {
        if capture.level_retry == 0 {
            assert_eq!(game.attempt, 1);
            assert_eq!(levels.0[0].max_moves, 1);
            let direction = Direction::ALL
                .into_iter()
                .find(|d| {
                    let delta = d.delta();
                    let travel =
                        motion
                            .terrain()
                            .travel(motion.cell, [delta.x as i64, delta.y as i64], 1);
                    let endpoint = offset(motion.cell, travel);
                    travel != [0, 0] && endpoint != mission.target && endpoint != HUB_ENTRY
                })
                .expect("first level must have an unsuccessful one-cell move for retry smoke");
            keys.press(KEY_CODES[direction.index()]);
            capture.level_retry = 1;
            return;
        }
        if game.attempt == 1 {
            return; // The automatic retry must work without a second key press.
        }
        assert_eq!(game.attempt, 2);
        assert_eq!(motion.cell, HUB_ENTRY);
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.cycle_repeats(), 1);
        assert!(!motion.recording() && !motion.replaying());
        capture.level_retry = 2;
        capture.level_preview = None;
        info!("Vimmer automatic retry passed: one failed move, no extra input, attempt 2");
    }
    let target = match game.mode {
        Mode::Hub => LEVELS_PORTAL,
        Mode::Level(index) => {
            capture.levels_seen = capture.levels_seen.max(index + 1);
            assert_eq!(
                game.attempt,
                if index == 0 { 2 } else { 1 },
                "level smoke must not silently retry"
            );
            mission.target
        }
        Mode::Journey | Mode::Palette => {
            panic!("level smoke selected an endless mode unexpectedly")
        }
    };
    if capture.route_revision != game.revision {
        capture.route_revision = game.revision;
        capture.route = match game.mode {
            Mode::Level(index) => {
                motion
                    .terrain()
                    .route_in_bounds(motion.cell, target, levels.0[index].bounds)
            }
            _ => motion.terrain().route(motion.cell, target, 64),
        }
        .expect("authored smoke route");
        capture.route_cursor = motion.cell;
        capture.level_batch_sent = false;
    }
    if matches!(game.mode, Mode::Level(_)) {
        if capture.level_batch_sent {
            return;
        }
        // One fresh edge starts recording; subsequent updates release G but
        // keep the recording latched, just like normal keyboard taps.
        if !motion.recording() {
            keys.press(KeyCode::KeyG);
        }
    }
    if chords.pending() {
        return;
    }
    if game.mode == Mode::Level(0) {
        // The first straight level is four cells: solve it via nested 2x2
        // cycles through real charging/U/P admission, leaving the outer open
        // to exercise automatic closure at the second G tap in the rendered app.
        assert_eq!(target, [4, 0]);
        let command = match capture.cycle_stage {
            0 | 2 => KeyCode::KeyA,
            1 | 3 => KeyCode::KeyU,
            4 => KeyCode::KeyL,
            5 => KeyCode::KeyP,
            6 => {
                keys.press(KeyCode::KeyG);
                capture.level_batch_sent = true;
                capture.smoke_moves += 1;
                capture.cycle_stage = 7;
                return;
            }
            _ => panic!("cycle smoke sent more than one batch"),
        };
        keys.press(command);
        capture.cycle_stage += 1;
        return;
    }
    if let Some(next) = capture.route.pop_front() {
        let delta = relative(next, capture.route_cursor);
        let direction = Direction::ALL
            .into_iter()
            .find(|d| d.delta() == delta)
            .expect("cardinal smoke route");
        keys.press(KEY_CODES[direction.index()]);
        capture.route_cursor = next;
    } else if matches!(game.mode, Mode::Level(_)) {
        keys.press(KeyCode::KeyG);
        capture.level_batch_sent = true;
        capture.smoke_moves += 1;
    }
}

pub fn verify(capture: &Capture, game: &Game, levels: &Levels, motion: &Motion) {
    assert_eq!(
        game.mode,
        Mode::Hub,
        "level pack must return to mode selection"
    );
    assert!(game.notice.starts_with("All levels complete"));
    assert_eq!(capture.levels_seen, levels.0.len());
    assert_eq!(
        capture.level_retry, 2,
        "automatic retry must be verified before solving"
    );
    assert_eq!(capture.smoke_moves, levels.0.len() as u64);
    assert_eq!(
        capture.cycle_stage, 7,
        "nested cycles must finish recording"
    );
    assert!(capture.cycle_playback_captured, "nested cycles must replay");
    assert!(!motion.moving());
    assert!(!motion.recording());
    assert!(!motion.replaying());
    assert_eq!(motion.moves(), 0, "returning to spawn clears attempt moves");
}
