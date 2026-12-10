use super::*;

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

fn playback_rate(app: &App) -> u8 {
    app.world().resource::<TextBuffer>().playback_rate()
}

#[test]
fn shift_steps_through_canvas_speed_presets_and_resets_after_completion() {
    let mut app = mode_app(Mode::Canvas);
    press(&mut app, KeyCode::ShiftLeft);
    assert_eq!(playback_rate(&app), 1);
    app.world_mut().resource_mut::<TextBuffer>().paste("llll");
    advance(&mut app, 0.0);
    assert_eq!(playback_rate(&app), 1, "holding Shift does not count");
    release(&mut app, KeyCode::ShiftLeft);

    for (tap, rate) in [2, 3, 5, 10, 10].into_iter().enumerate() {
        let shift = [KeyCode::ShiftLeft, KeyCode::ShiftRight][tap % 2];
        press(&mut app, shift);
        assert_eq!(playback_rate(&app), rate);
        let world = app.world();
        assert_eq!(
            world
                .resource::<TextBuffer>()
                .speed_hint(world.resource::<Motion>(), MotionMode::Full),
            Some(if rate == 10 {
                "enter / finish".into()
            } else {
                format!("shift / speed {rate}")
            })
        );
        advance(&mut app, 0.0);
        assert_eq!(playback_rate(&app), rate, "a hold cannot repeat");
        release(&mut app, shift);
        assert_eq!(playback_rate(&app), rate);
    }

    // This scaled frame crosses both a movement boundary and the ordinary
    // long-frame threshold. It must advance two cells, not just snap one.
    advance(&mut app, 0.029);
    let motion = app.world().resource::<Motion>();
    assert_eq!(motion.cell, [2, 0]);
    assert!(motion.moving());
    advance(&mut app, 0.014);
    assert_eq!(app.world().resource::<Motion>().cell, [3, 0]);
    assert!(!app.world().resource::<TextBuffer>().pending());
    assert_eq!(playback_rate(&app), 10, "the final move is still playing");
    advance(&mut app, 0.014);
    assert_eq!(app.world().resource::<Motion>().cell, [4, 0]);
    assert_eq!(playback_rate(&app), 1);
    app.world_mut().resource_mut::<TextBuffer>().paste("l");
    advance(&mut app, 0.0);
    advance(&mut app, 0.1);
    assert_eq!(app.world().resource::<Motion>().cell, [4, 0]);
}

#[test]
fn shift_speeds_committed_canvas_replay_but_not_recording_or_live_movement() {
    let mut app = mode_app(Mode::Canvas);
    press(&mut app, KeyCode::KeyL);
    release(&mut app, KeyCode::KeyL);
    press(&mut app, KeyCode::ShiftLeft);
    advance(&mut app, 0.08);
    assert_eq!(playback_rate(&app), 1);
    assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
    release(&mut app, KeyCode::ShiftLeft);
    advance(&mut app, 0.06);

    start_recording(&mut app);
    tap(&mut app, &[KeyCode::KeyL]);
    press(&mut app, KeyCode::ShiftRight);
    assert_eq!(playback_rate(&app), 1);
    release(&mut app, KeyCode::ShiftRight);
    finish_recording(&mut app);
    assert!(app.world().resource::<Motion>().replaying());
    press(&mut app, KeyCode::ShiftRight);
    assert_eq!(playback_rate(&app), 2);
    advance(&mut app, 0.075);
    assert_eq!(app.world().resource::<Motion>().cell, [2, 0]);
    assert_eq!(playback_rate(&app), 1);

    app.world_mut().resource_mut::<TextBuffer>().paste("ll");
    advance(&mut app, 0.0);
    press(&mut app, KeyCode::ShiftLeft);
    assert_eq!(playback_rate(&app), 2);
    press(&mut app, KeyCode::KeyC);
    assert_eq!(playback_rate(&app), 1);
    assert!(!app.world().resource::<Motion>().moving());
    assert!(!app.world().resource::<TextBuffer>().pending());
}

#[test]
fn shift_does_not_speed_playback_in_levels_or_with_no_motion() {
    for (mode, motion_mode) in [
        (Mode::Level(0), MotionMode::Full),
        (Mode::Canvas, MotionMode::None),
    ] {
        let mut app = mode_app(mode);
        app.world_mut().resource_mut::<Preferences>().motion = motion_mode;
        app.world_mut().resource_mut::<TextBuffer>().paste("ll");
        press(&mut app, KeyCode::ShiftLeft);
        assert_eq!(playback_rate(&app), 1);
    }
}

#[test]
fn enter_finishes_canvas_playback_with_the_same_ink_and_endpoint() {
    let mut skipped = mode_app(Mode::Canvas);
    let mut played = mode_app(Mode::Canvas);
    for app in [&mut skipped, &mut played] {
        app.world_mut()
            .resource_mut::<TextBuffer>()
            .paste("llagjkgl'lfj");
        advance(app, 0.0);
        advance(app, 0.06);
    }

    window_mut(&mut skipped).focused = false;
    press(&mut skipped, KeyCode::Enter);
    assert!(skipped.world().resource::<Motion>().moving());
    release(&mut skipped, KeyCode::Enter);
    window_mut(&mut skipped).focused = true;
    press(&mut skipped, KeyCode::Enter);
    assert!(!skipped.world().resource::<crate::Arrival>().0);

    for _ in 0..100 {
        advance(&mut played, 0.06);
    }
    let finished = skipped.world().resource::<Motion>();
    let normal = played.world().resource::<Motion>();
    assert!(!finished.moving() && !finished.replaying());
    assert!(!normal.moving() && !normal.replaying());
    assert!(
        !skipped
            .world()
            .resource::<TextBuffer>()
            .owns_movement(finished)
    );
    assert_eq!(playback_rate(&skipped), 1);
    assert_eq!(finished.position(), normal.position());
    assert_eq!(finished.moves(), normal.moves());
    assert_eq!(
        finished.ink.segments([0, 0], [-10, 10, -10, 10]),
        normal.ink.segments([0, 0], [-10, 10, -10, 10])
    );
}

#[test]
fn long_finish_keeps_ink_private_and_can_be_interrupted() {
    for cancel in [false, true] {
        let mut app = mode_app(Mode::Canvas);
        app.world_mut()
            .resource_mut::<TextBuffer>()
            .paste(&"l".repeat(512));
        advance(&mut app, 0.0);
        let revision = app.world().resource::<Motion>().ink.revision();
        press(&mut app, KeyCode::NumpadEnter);
        assert!(app.world().resource::<TextBuffer>().finishing());
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.ink.revision(), revision);
        if cancel {
            press(&mut app, KeyCode::KeyC);
        }
        for _ in 0..16 {
            advance(&mut app, 0.0);
        }
        let motion = app.world().resource::<Motion>();
        assert!(!app.world().resource::<TextBuffer>().owns_movement(motion));
        assert_eq!(motion.cell, [if cancel { 0 } else { 512 }, 0]);
    }
}

fn assert_erased(app: &App) {
    let motion = app.world().resource::<Motion>();
    assert!(!motion.recording() && !motion.replaying() && !motion.moving());
    assert!(motion.trace_tip(motion.cell).is_none());
    assert!(motion.ink.segments([0, 0], [-8, 8, -8, 8]).is_empty());
    assert!(
        motion
            .ink
            .segments([1000, -1000], [-2, 2, -2, 2])
            .is_empty()
    );
    assert!(!app.world().resource::<TextBuffer>().pending());
}

#[test]
fn held_backspace_clears_in_place_once_without_resetting_preferences_counter_or_view() {
    let mut app = mode_app(Mode::Canvas);
    app.add_systems(Update, fullmap::reconcile.after(crate::game::update));
    {
        let mut prefs = app.world_mut().resource_mut::<Preferences>();
        prefs.motion = MotionMode::None;
        prefs.minimap_size = 3;
        prefs.muted = true;
    }
    tap(&mut app, &[KeyCode::KeyF]);
    tap(&mut app, &[KeyCode::KeyL]); // Exact half-cell endpoint.
    tap(&mut app, &[KeyCode::KeyS]);
    tap(&mut app, &[KeyCode::KeyF]); // Retain unused half-distance charge.
    app.world_mut()
        .resource_mut::<Motion>()
        .ink
        .record([1000, -1000], [1, 1]);
    let position = app.world().resource::<Motion>().exact_position();
    let camera = app.world().resource::<Motion>().pose(true).camera;
    let scene = app.world().resource::<Game>().revision;
    {
        let mut map = app.world_mut().resource_mut::<MapState>();
        map.active = true;
        map.framing = Framing::Inspect;
    }
    tap(&mut app, &[KeyCode::Tab]);
    press(&mut app, KeyCode::Backspace);
    for _ in 0..3 {
        advance(&mut app, 0.25);
    }
    assert_eq!(
        app.world()
            .resource::<Game>()
            .action_hint(HeldAction::Clear),
        "del / hold to clear  75%"
    );
    assert!(
        !app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-2, 2, -2, 2])
            .is_empty()
    );
    advance(&mut app, 0.25);
    assert_erased(&app);
    assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
    assert_eq!(app.world().resource::<Game>().revision, scene);
    let motion = app.world().resource::<Motion>();
    assert_eq!(motion.exact_position(), position);
    assert_eq!(motion.pose(true).camera, camera);
    assert_eq!(motion.moves(), 1);
    assert_eq!(motion.distance_label(), "3.5");
    let revision = motion.ink.revision();
    assert_eq!(app.world().resource::<MapState>().framing, Framing::Inspect);
    assert!(app.world().resource::<MapState>().active);
    let prefs = app.world().resource::<Preferences>();
    assert!(prefs.controls_hidden && prefs.muted);
    assert_eq!(prefs.minimap_size, 3);
    hold_second(&mut app);
    assert_eq!(
        app.world().resource::<Motion>().ink.revision(),
        revision,
        "held key must not repeatedly clear"
    );
    release(&mut app, KeyCode::Backspace);
    tap(&mut app, &[KeyCode::KeyL]);
    assert_eq!(
        app.world().resource::<Motion>().exact_position(),
        crate::world::Position {
            cell: [4, 0],
            half: [0, 0]
        }
    );
    assert!(
        !app.world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-3, 3, -2, 2])
            .is_empty()
    );
}

#[test]
fn deletion_hold_cancels_on_release_focus_modifiers_c_stall_and_conflicting_escape() {
    for (key, cancel) in [KeyCode::Backspace, KeyCode::Delete]
        .into_iter()
        .flat_map(|key| (0..7).map(move |cancel| (key, cancel)))
    {
        let mut app = mode_app(Mode::Canvas);
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [0, 2]);
        let revision = app.world().resource::<Motion>().ink.revision();
        press(&mut app, key);
        advance(&mut app, 0.25);
        match cancel {
            0 => release(&mut app, key),
            1 => window_mut(&mut app).focused = false,
            2 => press(&mut app, KeyCode::SuperLeft),
            3 => press(&mut app, KeyCode::ControlLeft),
            4 => press(&mut app, KeyCode::KeyC),
            5 => advance(&mut app, 0.3),
            _ => press(&mut app, KeyCode::Escape),
        }
        advance(&mut app, 0.0);
        window_mut(&mut app).focused = true;
        for key in [
            KeyCode::SuperLeft,
            KeyCode::ControlLeft,
            KeyCode::KeyC,
            KeyCode::Escape,
        ] {
            release(&mut app, key);
        }
        hold_second(&mut app);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
        assert_eq!(
            app.world().resource::<Motion>().ink.revision(),
            revision,
            "case {cancel}"
        );
        release(&mut app, key);
        press(&mut app, key);
        hold_second(&mut app);
        assert_erased(&app);
    }
}

#[test]
fn enter_is_unbound_and_clear_keys_are_inert_outside_canvas() {
    for mode in [Mode::Canvas, Mode::Journey, Mode::Level(0), Mode::Hub] {
        let mut app = mode_app(mode);
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [0, 2]);
        let revision = app.world().resource::<Motion>().ink.revision();
        for key in [
            KeyCode::Enter,
            KeyCode::Delete,
            KeyCode::Backspace,
            KeyCode::Escape,
        ] {
            if (mode == Mode::Canvas && matches!(key, KeyCode::Backspace | KeyCode::Delete))
                || (mode.holds_to_hub() && key == KeyCode::Escape)
            {
                continue;
            }
            press(&mut app, key);
            hold_second(&mut app);
            release(&mut app, key);
            assert_eq!(app.world().resource::<Game>().mode, mode);
            assert_eq!(app.world().resource::<Motion>().ink.revision(), revision);
        }
    }
}

#[test]
fn forward_delete_clears_in_place_and_overlapping_aliases_never_rearm() {
    let mut app = mode_app(Mode::Canvas);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    tap(&mut app, &[KeyCode::KeyL]);
    tap(&mut app, &[KeyCode::KeyS]);
    let position = app.world().resource::<Motion>().exact_position();
    let scene = app.world().resource::<Game>().revision;
    press(&mut app, KeyCode::Delete);
    advance(&mut app, 0.25);
    press(&mut app, KeyCode::Backspace);
    advance(&mut app, 0.25);
    release(&mut app, KeyCode::Delete);
    advance(&mut app, 0.25);
    assert_eq!(
        app.world()
            .resource::<Game>()
            .action_hint(HeldAction::Clear),
        "del / hold to clear  75%"
    );
    advance(&mut app, 0.25);
    assert_erased(&app);
    let revision = app.world().resource::<Motion>().ink.revision();
    assert_eq!(app.world().resource::<Motion>().exact_position(), position);
    assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 4);
    assert_eq!(app.world().resource::<Game>().revision, scene);
    press(&mut app, KeyCode::Delete);
    release(&mut app, KeyCode::Backspace);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Motion>().ink.revision(), revision);
    release(&mut app, KeyCode::Delete);
    press(&mut app, KeyCode::Delete);
    hold_second(&mut app);
    assert!(app.world().resource::<Motion>().ink.revision() > revision);
    assert_erased(&app);
}

#[test]
fn clear_stops_active_full_motion_like_c_without_teleporting_to_spawn_or_resuming_held_input() {
    let mut app = mode_app(Mode::Canvas);
    app.world_mut().resource_mut::<Motion>().add_speed(998);
    press(&mut app, KeyCode::KeyL);
    advance(&mut app, crate::input::CHORD_SECONDS);
    assert!(app.world().resource::<Motion>().moving());
    press(&mut app, KeyCode::Backspace);
    hold_second(&mut app);
    let position = app.world().resource::<Motion>().exact_position();
    assert!(position.cell[0] > 0 && position.cell[0] < 999);
    assert_eq!(app.world().resource::<Motion>().moves(), 1);
    assert_erased(&app);
    hold_second(&mut app);
    assert_eq!(app.world().resource::<Motion>().exact_position(), position);
    assert_erased(&app);
    release(&mut app, KeyCode::KeyL);
    release(&mut app, KeyCode::Backspace);
    tap(&mut app, &[KeyCode::KeyL]);
    assert_eq!(
        app.world().resource::<Motion>().cell,
        [position.cell[0] + 1, 0]
    );
}

#[test]
fn clear_cancels_recording_segment_playback_and_private_none_work_without_republishing_ink() {
    for state in 0..3 {
        let mut app = mode_app(Mode::Canvas);
        app.world_mut().resource_mut::<Preferences>().motion = if state == 2 {
            MotionMode::None
        } else {
            MotionMode::Reduced
        };
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [1, 1]);
        start_recording(&mut app);
        if state == 0 {
            tap(&mut app, &[KeyCode::KeyL]);
            assert!(app.world().resource::<Motion>().recording());
        } else if state == 1 {
            for _ in 0..20 {
                tap(&mut app, &[KeyCode::KeyL]);
            }
            finish_recording(&mut app);
            assert!(app.world().resource::<Motion>().replaying());
        } else {
            let mut m = app.world_mut().resource_mut::<Motion>();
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
        }
        app.world_mut()
            .resource_mut::<TextBuffer>()
            .paste(&"a".repeat(100_000));
        assert!(app.world().resource::<TextBuffer>().pending());
        press(&mut app, KeyCode::Backspace);
        hold_second(&mut app);
        let position = app.world().resource::<Motion>().exact_position();
        assert_erased(&app);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Canvas);
        hold_second(&mut app);
        assert_eq!(app.world().resource::<Motion>().exact_position(), position);
        assert_erased(&app);
    }
}
