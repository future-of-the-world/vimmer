use super::*;
use bevy::{
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    window::{WindowEvent, WindowFocused},
};
use tests::{advance, mode_app, window_mut};

fn canvas() -> App {
    let mut app = mode_app(Mode::Canvas);
    app.add_plugins(InputPlugin);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    app
}

fn window(app: &mut App) -> Entity {
    app.world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .unwrap()
}

fn key(app: &mut App, key_code: KeyCode, logical_key: Key, state: ButtonState, repeat: bool) {
    let event = KeyboardInput {
        window: window(app),
        key_code,
        logical_key,
        state,
        repeat,
        text: None,
    };
    app.world_mut().write_message(event.clone());
    app.world_mut()
        .write_message(WindowEvent::KeyboardInput(event));
}

fn text_key(letter: char) -> KeyCode {
    match letter {
        ';' => KeyCode::Semicolon,
        'a' => KeyCode::KeyA,
        'h' => KeyCode::KeyH,
        'j' => KeyCode::KeyJ,
        'k' => KeyCode::KeyK,
        'l' => KeyCode::KeyL,
        'g' => KeyCode::KeyG,
        'd' => KeyCode::KeyD,
        'f' => KeyCode::KeyF,
        'c' => KeyCode::KeyC,
        '\'' => KeyCode::Quote,
        '9' => KeyCode::Digit9,
        _ => panic!("unmapped test key"),
    }
}

fn text_events(app: &mut App, text: &str) {
    for letter in text.chars() {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            key(
                app,
                text_key(letter),
                Key::Character(letter.to_string().into()),
                state,
                false,
            );
        }
    }
}

fn type_text(app: &mut App, text: &str) {
    text_events(app, text);
    advance(app, 0.0);
}

fn motion(app: &App) -> &Motion {
    app.world().resource::<Motion>()
}

#[test]
fn link_counter_shows_pending_distance_without_charging_the_outer_move() {
    let mut app = covered_render_tests::with_rendering(canvas());
    for (keys, expected) in [
        ("d", "6"),
        (";", "1"),
        ("f", "0.5"),
        ("d", "5.5"),
        ("l", "1"),
        ("k;", "1"),
    ] {
        type_text(&mut app, keys);
        let world = app.world_mut();
        let (_, text) = world
            .query::<(&SceneNode, &Text2d)>()
            .iter(world)
            .find(|(node, _)| matches!(node, SceneNode::Counter))
            .unwrap();
        assert_eq!(text.0, expected, "after {keys}");
    }
    assert_eq!(motion(&app).moves(), 1);
    assert_eq!(motion(&app).cell, [33, 6]);
}

#[cfg(not(feature = "ghost"))]
#[test]
fn links_and_cycles_work_without_ghost_art_or_eye_changes() {
    let mut app = covered_render_tests::with_rendering(canvas());
    for keys in ["g", ";kl", ";", "g"] {
        type_text(&mut app, keys);
        let world = app.world_mut();
        assert_eq!(world.query::<&art::LinkArt>().iter(world).count(), 0);
        for (node, transform) in world.query::<(&SceneNode, &Transform)>().iter(world) {
            if matches!(node, SceneNode::Eye) {
                assert_eq!(transform.scale.y, 1.0);
            }
        }
        assert!(
            world
                .resource::<DirectionChords>()
                .canvas_ghost(world.resource::<Game>(), world.resource::<Motion>())
                .is_none()
        );
    }
    assert_eq!(motion(&app).cell, [1, 1]);
    assert_eq!(motion(&app).moves(), 1);
}

#[cfg(feature = "ghost")]
#[test]
fn link_ghost_previews_one_landing_and_swaps_the_mouth_only_during_capture() {
    let mut app = covered_render_tests::with_rendering(canvas());
    for (keys, offset) in [
        (";", Some(Vec2::ZERO)),
        ("l", Some(Vec2::X)),
        ("k", Some(Vec2::ONE)),
        ("hhjj", Some(-Vec2::ONE)),
        ("lk", Some(Vec2::ZERO)),
        ("j", Some(Vec2::NEG_Y)),
        ("c", None),
        ("a", None),
        (";a;k", Some(Vec2::Y * 4.0)),
        (";fl", Some(Vec2::new(1.0, 4.0))),
        (";", None),
    ] {
        type_text(&mut app, keys);
        let world = app.world_mut();
        let mut count = 0;
        for (part, visibility, transform) in world
            .query::<(&art::LinkArt, &Visibility, &Transform)>()
            .iter(world)
        {
            count += 1;
            let shown = *visibility == Visibility::Inherited;
            match part {
                art::LinkArt::Smile => assert_eq!(shown, offset.is_none()),
                art::LinkArt::OpenMouth => assert_eq!(shown, offset.is_some()),
                art::LinkArt::Pupil(center) => {
                    let shift = transform.translation.truncate();
                    if let Some(direction) = offset.and_then(Vec2::try_normalize) {
                        let gaze = (*center + shift) * Vec2::new(1.0, art::LINK_EYE_HEIGHT);
                        assert!(gaze.normalize().abs_diff_eq(direction, 0.001), "{keys}");
                        assert!((gaze.length() - 1.38).abs() < 0.001);
                    } else {
                        assert_eq!(shift, Vec2::ZERO);
                    }
                }
                art::LinkArt::Ghost => {
                    assert_eq!(shown, offset.is_some());
                    if let Some(delta) = offset {
                        assert_eq!(transform.translation.truncate(), delta * CELL, "{keys}");
                    }
                }
            }
        }
        assert_eq!(count, 5);
        if offset.is_some() {
            assert_eq!(motion(&app).moves(), 0);
            assert_eq!(motion(&app).cell, [0, 0]);
        }
    }
    assert_eq!(motion(&app).moves(), 1);
    assert_eq!(motion(&app).cell, [1, 4]);
}

#[cfg(feature = "ghost")]
#[test]
fn one_ghost_follows_the_open_pass_and_folds_completed_cycles_and_links() {
    let mut app = covered_render_tests::with_rendering(canvas());
    let ink = motion(&app).ink.revision();
    for (keys, x, y) in [
        ("a", 0.0, 0.0),
        ("g", 0.0, 0.0),
        ("l", 1.0, 0.0),
        (";k", 1.0, 1.0),
        ("dgl", 2.0, 1.0),
        ("g", 7.0, 1.0),
        (";", 7.0, 1.0),
        ("a", 7.0, 1.0),
        ("g", 7.0, 1.0),
        ("'", 7.0, 1.0),
        ("f", 7.0, 1.0),
        ("j", 7.0, 0.5),
        ("g", 7.0, 0.0),
        (";fl;", 7.5, 0.0),
    ] {
        type_text(&mut app, keys);
        let world = app.world_mut();
        let (_, transform, visibility) = world
            .query::<(&art::LinkArt, &Transform, &Visibility)>()
            .iter(world)
            .find(|(part, ..)| matches!(part, art::LinkArt::Ghost))
            .unwrap();
        assert_eq!(
            *visibility == Visibility::Inherited,
            world.resource::<Motion>().recording()
        );
        assert_eq!(
            transform.translation.truncate(),
            Vec2::new(x, y) * CELL,
            "{keys}"
        );
        assert_eq!(motion(&app).cell, [0, 0]);
        assert_eq!(motion(&app).ink.revision(), ink);
    }
    type_text(&mut app, "g");
    assert_eq!(motion(&app).cell, [15, 0]);
    assert_eq!(motion(&app).moves(), 1);
    let world = app.world_mut();
    assert!(
        world
            .query::<(&art::LinkArt, &Visibility)>()
            .iter(world)
            .any(|(part, v)| matches!(part, art::LinkArt::Ghost) && *v == Visibility::Hidden)
    );
}

#[test]
fn typed_link_waits_for_close_and_records_as_one_move() {
    let mut app = canvas();
    type_text(&mut app, "g");
    type_text(&mut app, ";");
    type_text(&mut app, "l");
    advance(&mut app, 1.0); // Neither the chord window nor a long pause closes it.
    type_text(&mut app, "k");
    assert!(motion(&app).recording());
    assert_eq!(motion(&app).moves(), 0);
    assert_eq!(motion(&app).last_move_text(), None);
    type_text(&mut app, ";");
    type_text(&mut app, "g");
    assert_eq!(motion(&app).cell, [1, 1]);
    assert_eq!(motion(&app).moves(), 1);
    assert_eq!(motion(&app).last_move_text(), Some("g;kl;g"));
}

#[test]
fn ordered_link_events_share_a_frame_and_do_not_repeat_if_held() {
    let mut app = canvas();
    type_text(&mut app, "d'");
    text_events(&mut app, ";k");
    key(
        &mut app,
        KeyCode::KeyL,
        Key::Character("l".into()),
        ButtonState::Pressed,
        false,
    );
    key(
        &mut app,
        KeyCode::KeyL,
        Key::Character("l".into()),
        ButtonState::Pressed,
        true,
    );
    text_events(&mut app, ";");
    advance(&mut app, 0.0);
    for _ in 0..8 {
        advance(&mut app, 0.2);
    }
    assert_eq!(motion(&app).cell, [6, 6]);
    assert_eq!(motion(&app).moves(), 1);
    assert_eq!(motion(&app).last_move_text(), Some("'d;kl;"));
}

#[test]
fn two_links_in_one_update_stay_separate() {
    let mut app = canvas();
    type_text(&mut app, ";kl;;jh;");
    assert_eq!(motion(&app).cell, [1, 1]);
    advance(&mut app, 0.0);
    assert_eq!(motion(&app).cell, [0, 0]);
    assert_eq!(motion(&app).moves(), 2);
}

#[test]
fn linked_moves_follow_physical_keys_across_layouts() {
    for labels in ["жрож", "كاتك", "mhjm", "öhjö"] {
        let mut app = canvas();
        for (physical, label) in ";hj;".chars().zip(labels.chars()) {
            for state in [ButtonState::Pressed, ButtonState::Released] {
                key(
                    &mut app,
                    text_key(physical),
                    Key::Character(label.to_string().into()),
                    state,
                    false,
                );
            }
        }
        advance(&mut app, 0.0);
        assert_eq!(motion(&app).cell, [-1, -1]);
    }
}

#[test]
fn translated_semicolon_does_not_override_interrupt() {
    let mut app = canvas();
    type_text(&mut app, ";h");
    key(
        &mut app,
        KeyCode::KeyC,
        Key::Character(";".into()),
        ButtonState::Pressed,
        false,
    );
    advance(&mut app, 0.0);
    assert_eq!(motion(&app).cell, [0, 0]);
}

#[test]
fn modified_semicolon_is_not_admitted_even_if_released_in_the_same_update() {
    let mut app = canvas();
    key(
        &mut app,
        KeyCode::ControlLeft,
        Key::Control,
        ButtonState::Pressed,
        false,
    );
    text_events(&mut app, ";");
    key(
        &mut app,
        KeyCode::ControlLeft,
        Key::Control,
        ButtonState::Released,
        false,
    );
    type_text(&mut app, "l");
    assert_eq!(motion(&app).cell, [1, 0]);
}

#[test]
fn nested_link_waits_for_outer_close() {
    let mut app = canvas();
    type_text(&mut app, ";a;kl;l");
    assert_eq!(motion(&app).moves(), 0);
    type_text(&mut app, ";");
    assert_eq!(motion(&app).cell, [3, 2]);
    assert_eq!(motion(&app).moves(), 1);
}

#[test]
fn nested_script_waits_for_outer_close() {
    let mut app = canvas();
    type_text(&mut app, ";g;dk;lg");
    assert_eq!(motion(&app).moves(), 0);
    type_text(&mut app, ";");
    assert_eq!(motion(&app).cell, [1, 6]);
    assert_eq!(motion(&app).moves(), 1);
}

#[test]
fn invalid_group_discards_input_through_the_close() {
    for (bad, rest) in [(";kl9", "j"), (";g", "klg9"), (";kla;", "hj;9")] {
        let mut app = canvas();
        type_text(&mut app, bad);
        type_text(&mut app, rest);
        type_text(&mut app, ";");
        assert!(!motion(&app).recording(), "{bad}");
        assert_eq!(motion(&app).cell, [0, 0], "{bad}");
        assert_eq!(motion(&app).moves(), 0, "{bad}");
        type_text(&mut app, ";kl;");
        assert_eq!(motion(&app).cell, [1, 1], "{bad}");
    }
}

#[test]
fn incomplete_and_empty_links_do_not_stop_or_initiate_movement() {
    let mut app = canvas();
    type_text(&mut app, "9;;;9;");
    assert_eq!(motion(&app).moves(), 0);
    // A fresh ordinary direction typed in the same frame as a rejection
    // should not be swallowed with the incomplete link.
    type_text(&mut app, ";9;l");
    assert_eq!(motion(&app).cell, [1, 0]);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::Full;
    type_text(&mut app, ";kl;");
    assert!(motion(&app).moving());
    type_text(&mut app, ";");
    assert!(motion(&app).moving());
}

#[test]
fn typed_link_is_live_with_fullmap_open() {
    let mut app = canvas();
    app.world_mut().resource_mut::<Preferences>().minimap_size = 3;
    advance(&mut app, 0.0);
    key(
        &mut app,
        KeyCode::Equal,
        Key::Character("=".into()),
        ButtonState::Pressed,
        false,
    );
    advance(&mut app, 0.0);
    type_text(&mut app, ";k");
    for _ in 0..4 {
        advance(&mut app, 0.25);
    }
    key(
        &mut app,
        KeyCode::Equal,
        Key::Character("=".into()),
        ButtonState::Released,
        false,
    );
    advance(&mut app, 0.0);
    assert!(app.world().resource::<map_view::MapState>().active);
    // The pending link survives full-map entry and commits there.
    type_text(&mut app, "l;");
    assert!(app.world().resource::<map_view::MapState>().active);
    assert_eq!(motion(&app).cell, [1, 1]);
}

#[test]
fn interrupt_focus_loss_and_paste_discard_unfinished_links() {
    fn assert_closed(app: &App) {
        assert!(
            !app.world()
                .resource::<crate::input::DirectionChords>()
                .typed
                .capturing()
        );
    }
    let mut app = canvas();
    type_text(&mut app, ";kl");
    type_text(&mut app, "c");
    advance(&mut app, 0.0);
    assert_closed(&app);
    assert_eq!(motion(&app).moves(), 0);
    type_text(&mut app, ";k");
    text_events(&mut app, "l");
    let entity = window(&mut app);
    // A blur and restore can arrive before the next game update. The already
    // absorbed 'l' must not become an ordinary move when the link is canceled.
    for focused in [false, true] {
        app.world_mut()
            .write_message(WindowEvent::WindowFocused(WindowFocused {
                window: entity,
                focused,
            }));
    }
    advance(&mut app, 0.0);
    assert_closed(&app);
    assert_eq!(motion(&app).moves(), 0);
    type_text(&mut app, ";kl");
    window_mut(&mut app).focused = false;
    advance(&mut app, 0.0);
    window_mut(&mut app).focused = true;
    advance(&mut app, 0.0);
    assert_closed(&app);
    assert_eq!(motion(&app).moves(), 0);
    type_text(&mut app, ";kl");
    app.world_mut()
        .resource_mut::<buffer::TextBuffer>()
        .paste("l");
    advance(&mut app, 0.0);
    advance(&mut app, 0.0);
    assert_closed(&app);
    assert_eq!(motion(&app).cell, [1, 0]);
}
