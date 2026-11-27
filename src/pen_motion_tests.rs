//! Scoped ink modifier, publication boundaries, and exact picture output.
use super::*;
use crate::command::{Command, parse};

const VIEW: Vec2 = Vec2::new(960.0, 640.0);
const NONE: [bool; 4] = [false; 4];
const MODES: [MotionMode; 3] = [MotionMode::Full, MotionMode::Reduced, MotionMode::None];

fn script(m: &mut Motion, text: &str, mode: MotionMode) {
    for command in parse(text).unwrap() {
        let input = command.input(m);
        m.handle_input(input, 0.0, true, mode, VIEW);
    }
}

fn settle(m: &mut Motion, mode: MotionMode) -> Vec<Cell> {
    let mut landings = m.landings().to_vec();
    for _ in 0..10000 {
        if !m.moving() && !m.replaying() {
            return landings;
        }
        m.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW);
        landings.extend_from_slice(m.landings());
    }
    panic!("ink program did not settle");
}

fn segments(m: &Motion) -> Vec<(Vec2, Vec2)> {
    m.ink.segments([0, 0], [-20, 20, -20, 20])
}

fn assert_marks(m: &Motion, expected: &[(i32, i32)]) {
    let mut actual = segments(m);
    actual.sort_by(|a, b| a.0.x.total_cmp(&b.0.x).then(a.1.x.total_cmp(&b.1.x)));
    assert_eq!(
        actual,
        expected
            .iter()
            .map(|&(a, b)| (Vec2::new(a as f32, 0.0), Vec2::new(b as f32, 0.0)))
            .collect::<Vec<_>>(),
    );
}

#[test]
fn reversed_cycle_stamps_only_its_outer_endpoints() {
    for mode in MODES {
        let mut m = Motion::default();
        m.clear_ink();
        script(&mut m, "'gll", mode);
        assert!(m.recording() && !m.counter_draws_ink());
        assert!(segments(&m).is_empty());
        script(&mut m, "g", mode);
        assert_eq!(settle(&mut m, mode), [[2, 0]]);
        assert_eq!(m.cell, [2, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.last_move_text(), Some("'gllg"));
        assert_marks(&m, &[(0, 0), (2, 2)]);
        assert!(m.counter_draws_ink());
        script(&mut m, "l", mode);
        settle(&mut m, mode);
        assert!(segments(&m).contains(&(Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0))));
    }
}

#[test]
fn nested_and_simple_reversals_inherit_the_cycle_not_the_last_leg() {
    for (text, destination, marks) in [
        ("'g'll'lg", 3, &[(0, 0), (0, 1), (2, 3), (3, 3)][..]),
        ("'glll'glllgg", 6, &[(0, 0), (3, 4), (4, 5), (5, 6), (6, 6)]),
        ("'gl'glglg", 3, &[(0, 0), (1, 2), (3, 3)]),
        ("gl'gllglg", 4, &[(0, 0), (0, 1), (1, 1), (3, 3), (3, 4)]),
    ] {
        for mode in MODES {
            let mut m = Motion::default();
            script(&mut m, text, mode);
            assert_eq!(settle(&mut m, mode), [[destination, 0]], "{text}");
            assert_eq!(m.last_move_text(), Some(text));
            assert_marks(&m, marks);
        }
    }
}

#[test]
fn repeat_bodies_do_not_carry_ink_changes_or_stamp_at_repeat_boundaries() {
    for mode in MODES {
        let mut m = Motion::default();
        script(&mut m, "'ag'llg", mode);
        assert_eq!(settle(&mut m, mode), [[4, 0]]);
        assert_eq!(m.last_move_text(), Some("'ag'llg"));
        assert_marks(&m, &[(0, 0), (0, 1), (2, 3), (4, 4)]);
    }
}

#[test]
fn live_modifier_waits_for_the_next_move_and_copies_with_the_counter() {
    let mode = MotionMode::Full;
    let mut m = Motion::default();
    script(&mut m, "l", mode);
    m.tick_mode(STEP_SECONDS * 0.5, &[], NONE, true, mode, VIEW);
    let tip = m.trace_tip([0, 0]);
    assert!(tip.is_some());
    script(&mut m, "'", mode);
    assert_eq!(m.trace_tip([0, 0]), tip);
    assert!(!m.counter_draws_ink());
    assert_eq!(m.last_move_text(), Some("l"));
    settle(&mut m, mode);
    script(&mut m, "al", mode);
    settle(&mut m, mode);
    assert_eq!(m.last_move_text(), Some("'al"));
    assert_marks(&m, &[(0, 0), (0, 1), (1, 1), (3, 3)]);
    assert!(m.counter_draws_ink());
}

#[test]
fn two_reversals_cancel_and_do_not_open_a_nested_cycle() {
    for mode in MODES {
        let mut m = Motion::default();
        script(&mut m, "gl''g", mode);
        settle(&mut m, mode);
        assert_eq!(m.last_move_text(), Some("glg"));
        assert!(!m.recording());
        assert_marks(&m, &[(0, 0), (0, 1)]);
    }
}

#[test]
fn empty_or_blocked_inkless_operations_do_not_stamp_or_replace_copy() {
    for mode in MODES {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        script(&mut m, "h", mode);
        settle(&mut m, mode);
        m.clear_ink();
        m.cell = [0, 0];
        for text in ["'l", "'gg", "'gllg", "'dglg"] {
            script(&mut m, text, mode);
            assert!(settle(&mut m, mode).is_empty());
            assert!(segments(&m).is_empty(), "{text}");
            assert_eq!(m.last_move_text(), Some("h"));
            m.cancel_input();
        }
    }
}

#[test]
fn clipped_and_fractional_moves_stamp_the_exact_landing() {
    for mode in MODES {
        let mut m = Motion::new(Terrain::blocks([[3, 0]]));
        script(&mut m, "'dl", mode);
        settle(&mut m, mode);
        assert_eq!(m.cell, [2, 0]);
        assert_marks(&m, &[(0, 0), (2, 2)]);
        script(&mut m, "'fh", mode);
        settle(&mut m, mode);
        assert!(segments(&m).contains(&(Vec2::new(1.5, 0.0), Vec2::new(1.5, 0.0))));
    }
}

#[test]
fn interruption_never_stamps_the_unreached_end_of_a_scope() {
    let mut m = Motion::default();
    m.clear_ink();
    script(&mut m, "'gllg", MotionMode::Full);
    m.tick_mode(STEP_SECONDS * 0.5, &[], NONE, true, MotionMode::Full, VIEW);
    m.interrupt();
    assert_marks(&m, &[(0, 0)]);
    assert!(m.counter_draws_ink());
    assert!(!m.replaying());
}

#[test]
fn instant_large_scope_keeps_its_dots_private_and_preserves_a_new_prefix() {
    let charge = "d".repeat(8); // 41 × 41 exceeds the per-update budget.
    for cancel in [false, true] {
        let mut m = Motion::default();
        m.clear_ink();
        let text = format!("'{charge}g{charge}glgg");
        script(&mut m, &text, MotionMode::None);
        assert!(m.replaying() && m.teleport.is_some());
        assert!(segments(&m).is_empty());
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.last_move_text(), Some(text.as_str()));
        script(&mut m, "'", MotionMode::None);
        if cancel {
            m.interrupt();
            assert_marks(&m, &[]);
            assert!(m.counter_draws_ink());
        } else {
            settle(&mut m, MotionMode::None);
            assert_eq!(m.cell, [1681, 0]);
            assert!(!m.counter_draws_ink());
            assert!(
                m.ink
                    .segments([1681, 0], [-1, 1, -1, 1])
                    .contains(&(Vec2::ZERO, Vec2::ZERO))
            );
            script(&mut m, "l", MotionMode::None);
            assert_eq!(m.last_move_text(), Some("'l"));
        }
    }
}

#[test]
fn a_live_prefix_does_not_change_later_legs_in_an_active_replay() {
    let mode = MotionMode::Full;
    let mut m = Motion::default();
    script(&mut m, "gllg", mode);
    script(&mut m, "'", mode);
    settle(&mut m, mode);
    assert_marks(&m, &[(0, 0), (0, 1), (1, 2)]);
    assert!(!m.counter_draws_ink());
    script(&mut m, "l", mode);
    settle(&mut m, mode);
    assert_marks(&m, &[(0, 0), (0, 1), (1, 2), (2, 2), (3, 3)]);
}

#[test]
fn a_cycle_end_dot_survives_a_yield_during_successor_lookahead() {
    let mode = MotionMode::Full;
    let mut m = Motion::new(Terrain::blocks([[1, -1]]));
    m.clear_ink();
    // The inkless cycle ends at x=1. Each later blocked body takes three
    // instructions to scan, so the next live leg can't be found in one update.
    let text = format!("g'glg{}lg", "fgjg".repeat(400));
    script(&mut m, &text, mode);
    assert!(m.replaying() && m.batch.scan_end_dot && !m.moving());
    assert!(segments(&m).is_empty());
    settle(&mut m, mode);
    assert_marks(&m, &[(0, 0), (1, 1), (1, 2)]);
}

#[test]
fn a_modifier_is_recognized_as_its_own_token() {
    assert_eq!(
        parse("' '"),
        Some(vec![Command::ReverseInk, Command::ReverseInk])
    );
}
