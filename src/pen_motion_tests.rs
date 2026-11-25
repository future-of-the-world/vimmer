//! Executable relative pen semantics and interpreter publication boundaries.
use super::*;
use crate::command::{Command, CommandInput, parse};
const VIEW: Vec2 = Vec2::new(960.0, 640.0);
const NONE: [bool; 4] = [false; 4];

fn command(m: &mut Motion, c: Command, mode: MotionMode) -> bool {
    let input = c.input(m);
    m.handle_input(input, 0.0, true, mode, VIEW)
}
fn script(m: &mut Motion, text: &str, mode: MotionMode) -> usize {
    parse(text)
        .unwrap()
        .into_iter()
        .map(|c| usize::from(command(m, c, mode)))
        .sum()
}
fn settle(m: &mut Motion, mode: MotionMode) -> (usize, Vec<Cell>) {
    let mut sounds = 0;
    let mut landings = m.landings().to_vec();
    for _ in 0..10000 {
        if !m.moving() && !m.replaying() {
            return (sounds, landings);
        }
        sounds += usize::from(m.tick_mode(STEP_SECONDS, &[], NONE, true, mode, VIEW));
        landings.extend_from_slice(m.landings());
    }
    panic!("pen program failed to settle");
}
fn segments(m: &Motion) -> Vec<(Vec2, Vec2)> {
    m.ink.segments([0, 0], [-20, 20, -20, 20])
}
fn modes() -> [MotionMode; 3] {
    [MotionMode::Full, MotionMode::Reduced, MotionMode::None]
}

#[test]
fn exact_g_semicolon_dl_semicolon_kg_is_relative_literal_and_one_final_batch() {
    for mode in modes() {
        for down in [true, false] {
            let mut m = Motion::default();
            if !down {
                command(&mut m, Command::TogglePen, mode);
            }
            m.ink.record([-2, -2], [1, 0]);
            let before = segments(&m);
            assert_eq!(script(&mut m, "g;dl;k", mode), 0);
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(segments(&m), before);
            assert_eq!(m.pen_down(), down, "authoring is private");
            let first_sound = command(&mut m, Command::Record, mode);
            let (sounds, landings) = settle(&mut m, mode);
            assert_eq!(m.cell, [6, 1]);
            assert_eq!(m.pen_down(), down);
            assert_eq!(m.moves(), 1);
            assert_eq!(landings, [[6, 1]]);
            assert_eq!(
                usize::from(first_sound) + sounds,
                if mode == MotionMode::None { 1 } else { 2 }
            );
            assert_eq!(m.last_move_text(), Some("g;dl;kg"));
            let ink = segments(&m);
            assert!(before.iter().all(|segment| ink.contains(segment)));
            assert_eq!(
                ink.iter()
                    .filter(|(a, b)| a.y == 0.0 && b.y == 0.0 && a != b)
                    .count(),
                if down { 0 } else { 6 }
            );
            assert_eq!(
                ink.iter()
                    .filter(|(a, b)| a.x == 6.0 && b.x == 6.0 && a != b)
                    .count(),
                usize::from(down)
            );
            let copied = m.last_move_text().unwrap().to_owned();
            script(&mut m, &copied, mode);
            settle(&mut m, mode);
            assert_eq!(m.cell, [12, 2]);
            assert_eq!(m.pen_down(), down);
            assert_eq!(m.moves(), 2);
        }
    }
}

#[test]
fn parsing_and_standalone_copy_do_not_synthesize_setup_or_accept_invalid_suffixes() {
    assert_eq!(
        parse(";;"),
        Some(vec![Command::TogglePen, Command::TogglePen])
    );
    for text in [";(k;l)", ";l!", "g;dl;kg!", "(;)"] {
        assert_eq!(parse(text), None);
    }
    for mode in modes() {
        let mut m = Motion::default();
        assert!(!command(&mut m, Command::TogglePen, mode));
        assert_eq!(m.last_move_text(), Some(";"));
        assert_eq!(m.cycle_repeats(), 1);
        assert_eq!(m.moves(), 0);
        assert!(!m.pen_down());
        command(&mut m, Command::Move(vec![Direction::Right]), mode);
        settle(&mut m, mode);
        assert_eq!(m.last_move_text(), Some("l"));
        assert_eq!(segments(&m), vec![(Vec2::ZERO, Vec2::ZERO)]);
    }
}

#[test]
fn toggle_only_recording_commits_once_without_count_landing_or_sound() {
    for mode in modes() {
        let mut m = Motion::default();
        assert_eq!(script(&mut m, "g;g", mode), 0);
        assert_eq!(settle(&mut m, mode), (0, vec![]));
        assert!(!m.pen_down());
        assert_eq!(m.moves(), 0);
        assert_eq!(m.last_move_text(), Some("g;g"));
        script(&mut m, "g;;g", mode);
        settle(&mut m, mode);
        assert!(!m.pen_down());
        assert_eq!(m.last_move_text(), Some("g;;g"));
    }
}

#[test]
fn recording_preview_cancel_capacity_and_cycle_parity_are_not_public_state() {
    let mut m = Motion::default();
    script(&mut m, "gag;", MotionMode::Full); // two repetitions
    assert_eq!(m.pen_state_label(), "; / ink off");
    command(&mut m, Command::Close, MotionMode::Full);
    assert_eq!(m.pen_state_label(), "; / ink on");
    assert!(m.pen_down());
    m.interrupt();
    assert!(m.pen_down());
    command(&mut m, Command::Record, MotionMode::Full);
    for _ in 0..MAX_BATCH_MOVES {
        command(&mut m, Command::TogglePen, MotionMode::Full);
    }
    let preview = m.batch.preview_pen;
    command(&mut m, Command::TogglePen, MotionMode::Full);
    assert_eq!(m.batch.preview_pen, preview);
    assert_eq!(m.batch.authored, MAX_BATCH_MOVES);
    m.clear_ink();
    assert!(m.pen_down());
}

#[test]
fn nested_preview_entry_parity_survives_prefixes_and_explicit_or_automatic_closes() {
    for mode in modes() {
        for entry in [false, true] {
            for automatic in [false, true] {
                let mut m = Motion::default();
                if !entry {
                    command(&mut m, Command::TogglePen, mode);
                }
                // Prefix toggle, then two passes of [toggle + four inner toggles].
                script(&mut m, "g;ag;sg;", mode);
                assert_eq!(m.pen_down(), entry);
                if !automatic {
                    command(&mut m, Command::Close, mode);
                    assert_eq!(m.batch.preview_pen, entry);
                    command(&mut m, Command::Close, mode);
                    assert_eq!(m.batch.preview_pen, !entry);
                }
                command(&mut m, Command::Record, mode);
                assert_eq!(settle(&mut m, mode), (0, vec![]));
                assert_eq!(m.pen_down(), !entry);
                assert_eq!(m.moves(), 0);
                assert_eq!(m.last_move_text(), Some("g;ag;sg;ggg"));
            }
        }
    }
}

#[test]
fn nested_odd_even_and_huge_blocked_cycles_apply_net_toggle_parity() {
    for mode in modes() {
        for (text, down) in [
            ("gag;gg", true),
            ("gsg;gg", true),
            ("gdg;gg", true),
            ("gadg;gg", false),
            ("gadgag;ggg", true),
        ] {
            let mut m = Motion::default();
            script(&mut m, text, mode);
            settle(&mut m, mode);
            assert_eq!(m.pen_down(), down, "{text}");
            assert_eq!(m.moves(), 0);
        }
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        command(&mut m, Command::Record, mode);
        for _ in 0..100 {
            m.add_speed(998);
            command(&mut m, Command::Open, mode);
        }
        command(&mut m, Command::TogglePen, mode);
        command(&mut m, Command::Move(vec![Direction::Right]), mode);
        command(&mut m, Command::Record, mode);
        let (sound, landing) = settle(&mut m, mode);
        assert_eq!((sound, landing), (0, vec![]));
        assert!(!m.pen_down());
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cell, [0, 0]);
    }
}

#[test]
fn lookahead_and_trailing_toggles_publish_only_at_execution_and_normal_end() {
    for cancel in [false, true] {
        let mut m = Motion::default();
        script(&mut m, "gl;g", MotionMode::Full);
        assert!(m.pen_down(), "trailing toggle must remain speculative");
        assert!(m.step.as_ref().unwrap().draw);
        if cancel {
            m.tick_mode(0.0, &[], NONE, false, MotionMode::Full, VIEW);
            assert!(
                m.pen_down(),
                "focus settlement cannot publish terminal scan state"
            );
        } else {
            settle(&mut m, MotionMode::Full);
            assert!(!m.pen_down());
        }
    }
}

#[test]
fn live_xor_rebases_prefetched_moves_but_never_active_latch_or_past_ink() {
    let mut m = Motion::default();
    script(&mut m, "gl;kg", MotionMode::Full);
    assert!(m.step.as_ref().unwrap().draw);
    assert!(!m.batch.next_move.unwrap().draw);
    command(&mut m, Command::TogglePen, MotionMode::Full);
    assert!(!m.pen_down());
    assert!(m.step.as_ref().unwrap().draw);
    assert!(m.batch.next_move.unwrap().draw);
    settle(&mut m, MotionMode::Full);
    assert!(m.pen_down());
    assert_eq!(m.cell, [1, 1]);
    assert_eq!(segments(&m).len(), 4); // spawn, both legs, and executed pen-on dot
    assert_eq!(m.last_move_text(), Some("gl;kg"));
}

#[test]
fn half_collision_interrupt_and_mode_conversion_all_use_whole_move_latch() {
    for mode in [MotionMode::Full, MotionMode::Reduced] {
        for down in [true, false] {
            let mut m = Motion::new(Terrain::blocks([[2, 0]]));
            if !down {
                command(&mut m, Command::TogglePen, mode);
            }
            m.add_speed(5);
            m.subtract_half();
            command(&mut m, Command::Move(vec![Direction::Right]), mode);
            let latch = m.step.as_ref().unwrap().draw;
            command(&mut m, Command::TogglePen, mode);
            assert_eq!(m.step.as_ref().unwrap().draw, latch);
            m.tick_mode(STEP_SECONDS * 0.5, &[], NONE, true, MotionMode::Full, VIEW);
            m.tick_mode(0.0, &[], NONE, true, MotionMode::Reduced, VIEW);
            m.interrupt();
            assert_eq!(m.pen_down(), !down);
            let ink = segments(&m);
            assert_eq!(ink.iter().any(|(a, b)| a != b), down);
            if !down {
                assert!(ink.iter().all(|(a, b)| a == b));
            }
            assert_eq!(m.cycle_repeats(), 1);
            assert!(!m.has_fractional_distance());
        }
    }
}

fn large_program(m: &mut Motion, mode: MotionMode) {
    command(m, Command::Record, mode);
    m.add_speed(998);
    command(m, Command::Open, mode);
    m.add_speed(998);
    command(m, Command::Open, mode);
    script(m, ";l", mode);
    command(m, Command::Record, mode);
}

#[test]
fn none_work_pen_ink_position_and_terminal_are_private_live_toggle_survives_cancel() {
    for focus in [false, true] {
        let mut m = Motion::default();
        let revision = m.ink.revision();
        large_program(&mut m, MotionMode::None);
        assert!(m.teleport.is_some());
        assert!(m.pen_down());
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.ink.revision(), revision);
        command(&mut m, Command::TogglePen, MotionMode::None);
        assert!(
            !m.pen_down(),
            "explicit live toggle must be public during private work"
        );
        assert_eq!(m.cell, [0, 0]);
        if focus {
            m.tick_mode(0.0, &[], NONE, false, MotionMode::None, VIEW);
        } else {
            m.interrupt();
        }
        assert!(!m.pen_down());
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.ink.revision(), revision);
        assert!(!m.replaying());
    }
}

#[test]
fn control_only_scan_yields_resumes_and_can_cancel_without_executing_lookahead() {
    for cancel in [false, true] {
        let mut m = Motion::default();
        command(&mut m, Command::Record, MotionMode::Full);
        // 1,024 authored toggles + cycle closures force instruction-only yielding.
        for _ in 0..512 {
            command(&mut m, Command::Open, MotionMode::Full);
        }
        for _ in 0..511 {
            command(&mut m, Command::TogglePen, MotionMode::Full);
        }
        command(&mut m, Command::Record, MotionMode::Full);
        assert!(m.replaying());
        assert!(m.pen_down());
        if cancel {
            m.interrupt();
            assert!(m.pen_down());
        } else {
            settle(&mut m, MotionMode::Full);
            assert!(!m.pen_down());
        }
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cell, [0, 0]);
    }
}

#[test]
fn same_update_record_prior_cycle_toggle_fresh_direction_close_and_stop_order() {
    let mut m = Motion::default();
    m.handle_input(
        CommandInput {
            recording: true,
            recording_started: true,
            toggle_pen: true,
            presses: vec![Direction::Right],
            ..default()
        },
        0.0,
        true,
        MotionMode::Full,
        VIEW,
    );
    assert_eq!(m.batch.queue.len(), 2);
    m.handle_input(
        CommandInput {
            prior: vec![Direction::Up],
            cycle_start: true,
            toggle_pen: true,
            presses: vec![Direction::Left],
            cycle_end: true,
            ..default()
        },
        0.0,
        true,
        MotionMode::Full,
        VIEW,
    );
    assert_eq!(m.last_move_text(), Some("g;lkfg;hgg"));
    settle(&mut m, MotionMode::Full);
    assert_eq!(m.cell, [0, 1]);
    assert!(m.pen_down());
}

#[test]
fn scene_attempt_reset_down_but_c_clear_focus_retain_committed_state() {
    let mut m = Motion::default();
    command(&mut m, Command::TogglePen, MotionMode::Full);
    m.interrupt();
    assert!(!m.pen_down());
    m.clear_ink();
    assert!(!m.pen_down());
    m.tick_mode(0.0, &[], NONE, false, MotionMode::Full, VIEW);
    assert!(!m.pen_down());
    m.reset(Terrain::empty(), Some(4), None);
    assert!(m.pen_down());
}

#[test]
fn pen_up_diagonal_half_endpoint_then_drawing_never_bridges_the_gap() {
    for mode in modes() {
        let mut m = Motion::default();
        script(&mut m, ";f", mode);
        command(
            &mut m,
            Command::Move(vec![Direction::Right, Direction::Up]),
            mode,
        );
        settle(&mut m, mode);
        assert_eq!(
            m.exact_position(),
            Position {
                cell: [0, 0],
                half: [1, 1]
            }
        );
        assert_eq!(segments(&m), vec![(Vec2::ZERO, Vec2::ZERO)]);
        script(&mut m, ";", mode);
        command(&mut m, Command::Move(vec![Direction::Up]), mode);
        settle(&mut m, mode);
        let ink = segments(&m);
        assert_eq!(ink.len(), 3);
        assert!(ink.contains(&(Vec2::splat(0.5), Vec2::splat(0.5))));
        assert!(
            ink.iter()
                .filter(|(a, b)| a != b)
                .all(|(a, b)| a.x == 0.5 && b.x == 0.5 && a.y.min(b.y) >= 0.5)
        );
        assert_eq!(m.moves(), 2);
    }
}

#[test]
fn live_toggle_down_during_uninked_step_stamps_only_current_tail_even_if_interrupted() {
    for interrupt in [false, true] {
        let mut m = Motion::default();
        script(&mut m, ";", MotionMode::Full);
        command(
            &mut m,
            Command::Move(vec![Direction::Right]),
            MotionMode::Full,
        );
        m.tick_mode(STEP_SECONDS * 0.5, &[], NONE, true, MotionMode::Full, VIEW);
        let tail = m.public_travel([0, 0]).unwrap().1;
        command(&mut m, Command::TogglePen, MotionMode::Full);
        assert!(m.trace_tip([0, 0]).is_none());
        assert_eq!(segments(&m).len(), 2);
        assert!(segments(&m).contains(&(tail, tail)));
        if interrupt {
            m.interrupt();
        } else {
            settle(&mut m, MotionMode::Full);
        }
        assert!(m.pen_down());
        assert_eq!(segments(&m).len(), 2);
        assert!(segments(&m).iter().all(|(a, b)| a == b));
    }
}

#[test]
fn none_terminal_pen_publishes_atomically_and_live_xor_rebases_future_work() {
    for live in [false, true] {
        let mut m = Motion::default();
        command(&mut m, Command::Record, MotionMode::None);
        m.add_speed(998);
        command(&mut m, Command::Open, MotionMode::None);
        script(&mut m, ";l", MotionMode::None);
        command(&mut m, Command::Record, MotionMode::None);
        assert!(m.replaying());
        assert!(m.pen_down());
        if live {
            command(&mut m, Command::TogglePen, MotionMode::None);
        }
        let revision = m.ink.revision();
        let mut sounds = 0;
        for _ in 0..20 {
            let sound = m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
            sounds += usize::from(sound);
            if !m.replaying() {
                break;
            }
            assert_eq!(m.pen_down(), !live);
            assert_eq!(m.ink.revision(), revision);
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            assert!(m.landings().is_empty());
        }
        assert!(!m.replaying());
        assert_eq!(m.pen_down(), live);
        assert_eq!(m.cell, [999, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(sounds, 1);
        assert_eq!(m.landings(), &[[999, 0]]);
    }
}

#[test]
fn conversion_to_none_retains_active_latch_and_does_not_restart_the_script() {
    let mut m = Motion::default();
    script(&mut m, "g;l;kg", MotionMode::Full);
    assert!(!m.step.as_ref().unwrap().draw);
    command(&mut m, Command::TogglePen, MotionMode::Full);
    m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
    settle(&mut m, MotionMode::None);
    assert_eq!(m.cell, [1, 1]);
    assert!(!m.pen_down());
    assert_eq!(m.moves(), 1);
    assert_eq!(segments(&m), vec![(Vec2::ZERO, Vec2::ZERO)]);
}

#[test]
fn pen_on_stamps_are_local_deduplicated_and_do_not_spend_or_reset_charge() {
    for mode in modes() {
        let mut m = Motion::default();
        script(&mut m, ";dlf", mode);
        settle(&mut m, mode);
        m.add_speed(3);
        let (moves, speed, half) = (m.moves(), m.cycle_repeats(), m.has_fractional_distance());
        script(&mut m, ";", mode);
        let dot = (Vec2::new(6.0, 0.0), Vec2::new(6.0, 0.0));
        assert!(segments(&m).contains(&dot));
        assert_eq!(
            (m.moves(), m.cycle_repeats(), m.has_fractional_distance()),
            (moves, speed, half)
        );
        let revision = m.ink.revision();
        script(&mut m, ";;", mode);
        assert_eq!(m.ink.revision(), revision);
        assert_eq!(segments(&m).iter().filter(|s| **s == dot).count(), 1);
    }
}

#[test]
fn recorded_stamps_publish_at_execution_not_at_lookahead_or_preview() {
    for mode in modes() {
        let mut m = Motion::default();
        script(&mut m, "g;l;;k", mode);
        let origin = segments(&m);
        assert_eq!(origin, vec![(Vec2::ZERO, Vec2::ZERO)]);
        command(&mut m, Command::Record, mode);
        if mode != MotionMode::None {
            assert_eq!(segments(&m), origin, "successor lookahead is not execution");
        }
        settle(&mut m, mode);
        let dot = Vec2::new(1.0, 0.0);
        assert_eq!(m.cell, [1, 1]);
        assert!(!m.pen_down());
        assert_eq!(segments(&m).len(), 2);
        assert!(segments(&m).contains(&(dot, dot)));
        assert_eq!(m.moves(), 1);
    }
}

#[test]
fn terminal_and_stationary_cycle_stamps_match_in_all_motion_modes() {
    for program in ["g;l;;g", "g;l;ag;gg", "g;l;ag;ag;ggg"] {
        let mut reference = None;
        for mode in modes() {
            let mut m = Motion::new(Terrain::blocks([[2, 0]]));
            script(&mut m, program, mode);
            settle(&mut m, mode);
            let mut ink: Vec<_> = segments(&m)
                .into_iter()
                .map(|(a, b)| {
                    (
                        a.to_array().map(f32::to_bits),
                        b.to_array().map(f32::to_bits),
                    )
                })
                .collect();
            ink.sort();
            let result = (m.exact_position(), m.pen_down(), m.moves(), ink);
            if let Some(expected) = &reference {
                assert_eq!(&result, expected, "{program}: {mode:?}");
            } else {
                reference = Some(result);
            }
            let dot = Vec2::new(1.0, 0.0);
            assert!(segments(&m).contains(&(dot, dot)), "{program}: {mode:?}");
        }
    }
}

#[test]
fn public_live_on_stamp_survives_private_none_commit_or_cancel_at_public_point() {
    for cancel in [false, true] {
        let mut m = Motion::default();
        script(&mut m, ";l", MotionMode::None);
        // Odd repeated toggle/move program, long enough to yield privately.
        script(&mut m, "g", MotionMode::None);
        m.add_speed(998);
        script(&mut m, "g;lgg", MotionMode::None);
        assert!(m.teleport.is_some());
        assert_eq!(m.cell, [1, 0]);
        assert!(!m.pen_down());
        command(&mut m, Command::TogglePen, MotionMode::None);
        let point = Vec2::new(1.0, 0.0);
        assert!(segments(&m).contains(&(point, point)));
        if cancel {
            m.interrupt();
        } else {
            settle(&mut m, MotionMode::None);
        }
        assert!(segments(&m).contains(&(point, point)));
        if cancel {
            assert_eq!(m.cell, [1, 0]);
            assert!(m.pen_down());
        }
    }
}

#[test]
fn blocked_non_pen_batches_and_cancelled_control_scan_preserve_previous_copy_unit() {
    let mut m = Motion::new(Terrain::blocks([[1, 0]]));
    command(&mut m, Command::TogglePen, MotionMode::Full);
    assert_eq!(m.last_move_text(), Some(";"));
    script(&mut m, "gfglgg", MotionMode::Full);
    settle(&mut m, MotionMode::Full);
    assert_eq!(m.last_move_text(), Some(";"));
    command(&mut m, Command::Record, MotionMode::Full);
    for _ in 0..512 {
        command(&mut m, Command::Open, MotionMode::Full);
    }
    for _ in 0..511 {
        command(&mut m, Command::TogglePen, MotionMode::Full);
    }
    command(&mut m, Command::Record, MotionMode::Full);
    assert!(m.replaying());
    assert_eq!(m.last_move_text(), Some(";"));
    m.interrupt();
    assert_eq!(m.last_move_text(), Some(";"));
}
