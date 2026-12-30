use super::*;
use crate::{
    Preferences,
    buffer_tests::{paste, with_clipboard},
    map_view::ruler_stride,
    motion::{Motion, MotionMode},
    scene::{self, WorldNode},
    tests::{advance, mode_app, tap, window_mut},
};
use bevy::{
    audio::{AudioSource, Decodable},
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
        mouse::MouseButtonInput,
    },
};

fn app() -> App {
    let mut app = with_clipboard(mode_app(Mode::Canvas));
    app.world_mut().spawn(Camera2d);
    app.add_message::<KeyboardInput>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .init_resource::<fullmap::smoke::Smoke>()
        .add_systems(
            Startup,
            |mut commands: Commands,
             mut meshes: ResMut<Assets<Mesh>>,
             mut mats: ResMut<Assets<ColorMaterial>>| {
                scene::spawn(&mut commands, &mut meshes, &mut mats);
                fullmap::spawn(&mut commands, &mut meshes, &mut mats);
            },
        )
        .add_systems(
            Update,
            (scene::paint, fullmap::paint)
                .chain()
                .after(CanvasSystems::Play),
        )
        .add_systems(PostUpdate, crate::hud::apply_visibility)
        .add_plugins(plugin);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    advance(&mut app, 0.0);
    app
}

fn paper(app: &mut App) -> Option<Projection> {
    app.world_mut()
        .query::<&fullmap::FullmapPaper>()
        .single(app.world())
        .unwrap()
        .0
}

fn open_fullmap(app: &mut App) {
    for _ in 0..3 {
        tap(app, &[KeyCode::Equal]);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Equal);
    advance(app, 0.0);
    for _ in 0..4 {
        advance(app, 0.25);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Equal);
    advance(app, 0.0);
    assert!(paper(app).is_some());
}

fn widest_fullmap(app: &mut App) {
    open_fullmap(app);
    tap(app, &[KeyCode::Minus]);
    tap(app, &[KeyCode::Minus]);
    assert_eq!(ruler_stride(paper(app).unwrap(), None), 10);
}

fn badge(app: &mut App) -> &str {
    let mut nodes = app.world_mut().query::<(&WorldNode, &Text2d)>();
    &nodes
        .iter(app.world())
        .find(|(node, _)| matches!(node, WorldNode::ModeLabel))
        .unwrap()
        .1
        .0
}

fn drawing(app: &App) -> &[[f32; 3]] {
    let handle = &app.world().resource::<Session>().screen.mesh;
    app.world()
        .resource::<Assets<Mesh>>()
        .get(handle)
        .unwrap()
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap()
}

fn assets(app: &App) -> (usize, usize) {
    (
        app.world().resource::<Assets<Mesh>>().len(),
        app.world().resource::<Assets<ColorMaterial>>().len(),
    )
}

#[test]
fn a_paste_cannot_open_or_zoom_the_map_or_arm_a_later_launch() {
    let mut app = app();
    let baseline = assets(&app);
    paste(&mut app, "doom");
    assert!(!app.world().contains_resource::<Session>());
    assert!(paper(&mut app).is_none());
    open_fullmap(&mut app);
    // Exercise every closer stop, down to the one immediately before admission.
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::Equal]);
    for stride in [1, 2, 3, 5] {
        let before = paper(&mut app).unwrap();
        assert_eq!(ruler_stride(before, None), stride);
        paste(&mut app, "doom");
        assert!(!app.world().contains_resource::<Session>());
        assert_eq!(paper(&mut app), Some(before));
        assert_eq!(badge(&mut app), "canvas");
        tap(&mut app, &[KeyCode::Minus]);
    }
    assert_eq!(ruler_stride(paper(&mut app).unwrap(), None), 10);
    assert!(!app.world().contains_resource::<Session>());
    // A remembered widest zoom is not enough if the full map has since closed.
    tap(&mut app, &[KeyCode::Escape]);
    paste(&mut app, "doom");
    assert!(paper(&mut app).is_none());
    assert!(!app.world().contains_resource::<Session>());
    assert_eq!(assets(&app), baseline);
}

#[test]
fn only_exact_interactive_pastes_launch() {
    let mut app = app();
    widest_fullmap(&mut app);
    let baseline = assets(&app);
    for key in [KeyCode::KeyD, KeyCode::KeyO, KeyCode::KeyO, KeyCode::KeyM] {
        tap(&mut app, &[key]);
        assert!(!app.world().contains_resource::<Session>());
    }
    for text in ["gdoomg", "doom\n", "Doom", "g doom g", " doom", "jdoom"] {
        paste(&mut app, text);
        assert!(
            !app.world().contains_resource::<Session>(),
            "paste: {text:?}"
        );
    }
    // URL/startup script playback deliberately bypasses the clipboard ingress.
    app.world_mut().resource_mut::<TextBuffer>().paste("doom");
    advance(&mut app, 0.05);
    assert!(!app.world().contains_resource::<Session>());
    assert_eq!(assets(&app), baseline);
}

fn primary_window(app: &mut App) -> Entity {
    app.world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .unwrap()
}

fn key(app: &mut App, key_code: KeyCode, state: ButtonState, repeat: bool) {
    let window = primary_window(app);
    let logical_key = match key_code {
        KeyCode::ShiftLeft | KeyCode::ShiftRight => Key::Shift,
        KeyCode::SuperLeft => Key::Super,
        KeyCode::Escape => Key::Escape,
        KeyCode::ArrowRight => Key::ArrowRight,
        KeyCode::Backslash => Key::Character("\\".into()),
        KeyCode::KeyK => Key::Character("k".into()),
        KeyCode::KeyW => Key::Character("w".into()),
        KeyCode::KeyV => Key::Character("v".into()),
        _ => panic!("unsupported test key"),
    };
    app.world_mut().write_message(KeyboardInput {
        key_code,
        logical_key,
        state,
        repeat,
        text: None,
        window,
    });
}

#[test]
fn repeated_paste_play_exit_and_move_without_waiting_for_unrelated_releases() {
    use ButtonState::{Pressed, Released};
    use KeyCode::*;

    let mut app = app();
    widest_fullmap(&mut app);
    paste(&mut app, "doom");
    // The rest of the scenario goes through Bevy's input ingestion, including OS repeats.
    app.add_plugins(InputPlugin);
    let window = primary_window(&mut app);

    for (cycle, shift) in [ShiftLeft, ShiftRight].into_iter().enumerate() {
        assert_eq!(badge(&mut app), "doom");
        let before = paper(&mut app).unwrap();
        let initial = drawing(&app).to_vec();
        key(&mut app, KeyW, Pressed, false);
        key(&mut app, ArrowRight, Pressed, false);
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: Pressed,
            window,
        });
        for _ in 0..30 {
            advance(&mut app, 1.0 / 60.0);
        }
        assert!(drawing(&app) != initial, "Doom ink must animate");
        assert_eq!(paper(&mut app), Some(before));
        assert_eq!(app.world().resource::<Motion>().moves(), cycle as u64);

        key(&mut app, shift, Pressed, false);
        key(&mut app, Escape, Pressed, false);
        advance(&mut app, 0.0);
        assert_eq!(badge(&mut app), "canvas");
        assert_eq!(paper(&mut app), Some(before));
        assert!(app.world().contains_resource::<OwnsControls>());

        // Move immediately, while Doom keys and the fire button are still held.
        // One cycle releases the exit chord in the very same frame as the move;
        // the other simulates missing exit key-ups and continued OS key repeats.
        if cycle == 0 {
            key(&mut app, Escape, Released, false);
            key(&mut app, shift, Released, false);
        } else {
            key(&mut app, Escape, Pressed, true);
        }
        key(&mut app, KeyK, Pressed, false);
        key(&mut app, ArrowRight, Pressed, true);
        advance(&mut app, 0.0);
        key(&mut app, KeyK, Released, false);
        for _ in 0..3 {
            advance(&mut app, 0.15);
        }
        assert_eq!(app.world().resource::<Motion>().moves(), cycle as u64 + 1);
        let followed = paper(&mut app).expect("the exit chord must not close the full map");
        assert_eq!(
            followed.center_point().cell[0],
            before.center_point().cell[0]
        );
        assert_eq!(
            followed.center_point().cell[1],
            before.center_point().cell[1] + 1
        );

        // A deliberate re-press must work whether the release arrives in the
        // same update or was never delivered at all.
        if cycle == 0 {
            key(&mut app, ArrowRight, Released, false);
        }
        key(&mut app, ArrowRight, Pressed, false);
        advance(&mut app, 0.0);
        assert_ne!(paper(&mut app), Some(followed));
        key(&mut app, ArrowRight, Released, false);
        advance(&mut app, 0.0);

        if cycle == 0 {
            // Recenter in follow mode and paste again without waiting for W or the mouse.
            key(&mut app, Backslash, Pressed, false);
            advance(&mut app, 0.0);
            key(&mut app, Backslash, Released, false);
            key(&mut app, SuperLeft, Pressed, false);
            key(&mut app, KeyV, Pressed, false);
            advance(&mut app, 0.0);
            assert_eq!(badge(&mut app), "doom");
            assert!(!app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyW));
            assert!(
                !app.world()
                    .resource::<ButtonInput<MouseButton>>()
                    .pressed(MouseButton::Left)
            );
            key(&mut app, KeyV, Released, false);
            key(&mut app, SuperLeft, Released, false);
            advance(&mut app, 0.0);
            key(&mut app, KeyW, Released, false);
            app.world_mut().write_message(MouseButtonInput {
                button: MouseButton::Left,
                state: Released,
                window,
            });
            advance(&mut app, 0.0);
        }
    }
}

fn music_state(app: &mut App) -> (Entity, bool) {
    let (entity, settings) = app
        .world_mut()
        .query_filtered::<(Entity, &PlaybackSettings), With<audio::Music>>()
        .single(app.world())
        .unwrap();
    (entity, settings.paused)
}

fn voice_count(app: &mut App) -> usize {
    app.world_mut()
        .query::<&audio::Voice>()
        .iter(app.world())
        .count()
}

fn fire(app: &mut App) {
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    for _ in 0..16 {
        advance(app, 1.0 / 60.0);
    }
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Space);
}

#[test]
fn audio_plays_on_simulated_fire_and_follows_mute_pause_focus_restart_and_exit() {
    let mut app = app();
    // Inspect scheduled audio without opening a window or relying on a device.
    app.init_resource::<Assets<AudioSource>>()
        .init_resource::<Assets<music::Track>>();
    app.world_mut().resource_mut::<Preferences>().muted = true;
    widest_fullmap(&mut app);
    paste(&mut app, "doom");
    fire(&mut app);
    assert_eq!(voice_count(&mut app), 0);
    assert_eq!(
        app.world_mut()
            .query::<&audio::Music>()
            .iter(app.world())
            .count(),
        0
    );

    tap(&mut app, &[KeyCode::KeyM]);
    let (song, paused) = music_state(&mut app);
    assert!(!paused);
    assert_eq!(
        voice_count(&mut app),
        0,
        "no queued effects from muted gameplay"
    );
    let source = app.world().get::<AudioPlayer<music::Track>>(song).unwrap();
    let track = app
        .world()
        .resource::<Assets<music::Track>>()
        .get(&source.0)
        .unwrap();
    assert!(
        track
            .decoder()
            .take(66_150)
            .any(|sample| sample.abs() > 0.005)
    );
    fire(&mut app);
    assert!(
        voice_count(&mut app) > 0,
        "a real simulated shot schedules a sound"
    );
    tap(&mut app, &[KeyCode::KeyM]);
    assert!(app.world().resource::<Preferences>().muted);
    assert_eq!(music_state(&mut app), (song, true));
    assert_eq!(voice_count(&mut app), 0);
    tap(&mut app, &[KeyCode::KeyM]);
    assert_eq!(music_state(&mut app), (song, false));

    window_mut(&mut app).focused = false;
    advance(&mut app, 0.02);
    assert_eq!(music_state(&mut app), (song, true));
    window_mut(&mut app).focused = true;
    advance(&mut app, 0.02);
    assert_eq!(music_state(&mut app), (song, true));
    tap(&mut app, &[KeyCode::Escape]);
    assert_eq!(music_state(&mut app), (song, false));
    tap(&mut app, &[KeyCode::Escape]);
    assert_eq!(music_state(&mut app), (song, true));
    tap(&mut app, &[KeyCode::KeyR]);
    let (new_song, paused) = music_state(&mut app);
    assert_ne!(new_song, song);
    assert!(!paused);
    fire(&mut app);
    assert!(voice_count(&mut app) > 0);

    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Escape]);
    assert_eq!(voice_count(&mut app), 0);
    assert!(app.world().resource::<Assets<AudioSource>>().is_empty());
    assert_eq!(
        app.world_mut()
            .query::<&audio::Music>()
            .iter(app.world())
            .count(),
        0
    );
    paste(&mut app, "doom");
    assert_ne!(music_state(&mut app).0, new_song);
    assert_eq!(voice_count(&mut app), 0);
}

fn assert_sheet_interface(app: &mut App, hidden: bool) {
    assert_eq!(
        app.world().resource::<Preferences>().controls_hidden,
        hidden
    );
    let mut nodes = app.world_mut().query::<(&WorldNode, &Visibility)>();
    let (_, badge) = nodes
        .iter(app.world())
        .find(|(node, _)| matches!(node, WorldNode::ModeLabel))
        .unwrap();
    assert_eq!(*badge == Visibility::Hidden, hidden);
    let mut nodes = app.world_mut().query::<(&fullmap::FullNode, &Transform)>();
    assert_eq!(
        !nodes.iter(app.world()).any(|(node, t)| {
            matches!(node, fullmap::FullNode::Text(i) if *i >= 5) && t.scale != Vec3::ZERO
        }),
        hidden,
        "map ruler labels follow the shared interface setting"
    );
}

fn assert_doom_interface(app: &mut App, hidden: bool) {
    assert_sheet_interface(app, hidden);
    let mut labels = app.world_mut().query::<(&screen::Label, &Visibility)>();
    assert_eq!(labels.iter(app.world()).count(), 2);
    for (_, visibility) in labels.iter(app.world()) {
        assert_eq!(*visibility == Visibility::Hidden, hidden);
    }
    let mut frame = app
        .world_mut()
        .query_filtered::<(&Visibility, &Transform), With<screen::Frame>>();
    let (visibility, transform) = frame.single(app.world()).unwrap();
    assert_eq!(*visibility, Visibility::Inherited);
    assert_eq!(transform.scale, Vec3::ONE);
}

#[test]
fn tab_hides_doom_interface_without_moving_the_drawing_or_removing_the_grid() {
    let mut app = app();
    widest_fullmap(&mut app);
    let projection = paper(&mut app);
    tap(&mut app, &[KeyCode::Tab]);
    assert_sheet_interface(&mut app, true);
    let gridless = app.world().resource::<fullmap::Layers>().terrain_rebuilds;

    paste(&mut app, "doom");
    assert_doom_interface(&mut app, true);
    let grid = app.world().resource::<fullmap::Layers>().terrain_rebuilds;
    assert!(
        grid > gridless,
        "Doom retains the grid even when opened with controls hidden"
    );
    tap(&mut app, &[KeyCode::Tab]);
    assert_doom_interface(&mut app, false);
    tap(&mut app, &[KeyCode::Escape]);
    assert!(app.world().resource::<Session>().paused);
    let paused_drawing = drawing(&app).to_vec();
    tap(&mut app, &[KeyCode::Tab]);
    assert_doom_interface(&mut app, true);
    assert_eq!(paper(&mut app), projection);
    assert_eq!(
        app.world().resource::<fullmap::Layers>().terrain_rebuilds,
        grid
    );
    assert_eq!(drawing(&app), paused_drawing);
    tap(&mut app, &[KeyCode::Tab]);
    assert_doom_interface(&mut app, false);
    assert!(app.world().resource::<Session>().paused);
    tap(&mut app, &[KeyCode::Tab]);
    assert_doom_interface(&mut app, true);

    tap(&mut app, &[KeyCode::KeyM]);
    assert!(app.world().resource::<Preferences>().muted);
    tap(&mut app, &[KeyCode::Escape]);
    assert!(!app.world().resource::<Session>().paused);
    assert_doom_interface(&mut app, true);
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Escape]);
    assert!(!app.world().contains_resource::<Session>());
    assert_sheet_interface(&mut app, true);
    assert_eq!(paper(&mut app), projection);
    tap(&mut app, &[KeyCode::Tab]);
    assert_sheet_interface(&mut app, false);
}

#[test]
fn only_the_transient_ink_changes_and_exit_restores_the_previous_view() {
    let mut first = None;
    for inspect in [false, true] {
        let mut app = app();
        paste(&mut app, "'lj");
        let motion = app.world().resource::<Motion>();
        let before = (
            motion.exact_position(),
            motion.moves(),
            motion.last_move_text().map(str::to_owned),
            motion.ink.revision(),
        );
        let baseline = assets(&app);
        widest_fullmap(&mut app);
        if inspect {
            tap(&mut app, &[KeyCode::Backslash]);
            tap(&mut app, &[KeyCode::ArrowRight]);
        }
        let prior_projection = paper(&mut app);
        assert_eq!(badge(&mut app), "canvas");
        paste(&mut app, "doom");
        let p = paper(&mut app).unwrap();
        assert_eq!(Some(p), prior_projection);
        assert_eq!(badge(&mut app), "doom");
        let mut labels = app.world_mut().query::<(&screen::Label, &Text2d)>();
        assert!(
            labels
                .iter(app.world())
                .any(|(label, text)| matches!(label, screen::Label::Title)
                    && text.0 == "Vimmerdoom / E1M1")
        );
        assert_eq!(assets(&app), (baseline.0 + 2, baseline.1 + 1));
        let (parent, material) = app
            .world_mut()
            .query_filtered::<(&ChildOf, &MeshMaterial2d<ColorMaterial>), With<screen::Frame>>()
            .single(app.world())
            .unwrap();
        let parent = parent.parent();
        let ink = app
            .world()
            .resource::<Assets<ColorMaterial>>()
            .get(&material.0)
            .unwrap();
        assert_eq!(ink.color, Color::WHITE); // Fullmap meshes supply vertex colors.
        assert!(ink.texture.is_none());
        assert!(app.world().get::<fullmap::FullmapPaper>(parent).is_some());
        let initial = drawing(&app).to_vec();
        assert!(
            initial.len() > 6
                && initial
                    .iter()
                    .all(|v| p.content.contains(Vec2::new(v[0], v[1])))
        );
        let rgba = app.world().resource::<Session>().play.pixels();
        if let Some(first) = &first {
            assert!(rgba == first);
        } else {
            first = Some(rgba.to_vec());
        }
        let redraws = app.world().resource::<fullmap::Layers>().ink_rebuilds;
        let mut nodes = app.world_mut().query::<(&fullmap::FullNode, &Transform)>();
        assert!(
            nodes
                .iter(app.world())
                .any(|(n, t)| matches!(n, fullmap::FullNode::Text(i) if *i >= 5)
                    && t.scale != Vec3::ZERO),
            "live rulers"
        );
        assert!(nodes.iter(app.world()).all(|(n, t)| !matches!(n, fullmap::FullNode::Text(3|4)) || t.scale == Vec3::ZERO), "no stale navigation hints");
        // Simultaneous game movement, Vimmer shortcuts, a pointer and a script paste.
        for key in [
            KeyCode::KeyW,
            KeyCode::ArrowRight,
            KeyCode::KeyL,
            KeyCode::Delete,
        ] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        paste(&mut app, "jjjj");
        for _ in 0..70 {
            advance(&mut app, 1.0 / 60.0);
        }
        assert!(
            drawing(&app) != initial,
            "the rendered ink, not just the engine, must animate"
        );
        assert_eq!(
            app.world().resource::<fullmap::Layers>().ink_rebuilds,
            redraws
        );
        assert!(!app.world().resource::<Preferences>().muted);
        assert!(!app.world().resource::<Preferences>().controls_hidden);
        assert!(!app.world().resource::<TextBuffer>().pending());
        assert_eq!(paper(&mut app), Some(p));
        window_mut(&mut app).focused = false;
        advance(&mut app, 1.0);
        assert!(app.world().resource::<Session>().paused);
        window_mut(&mut app).focused = true;
        tap(&mut app, &[KeyCode::Escape]);
        assert!(!app.world().resource::<Session>().paused);
        tap(&mut app, &[KeyCode::Escape]);
        assert!(app.world().resource::<Session>().paused);
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Escape]);
        assert!(!app.world().contains_resource::<Session>());
        assert_eq!(badge(&mut app), "canvas");
        assert_eq!(assets(&app), baseline);
        assert!(
            app.world_mut()
                .query_filtered::<Entity, With<screen::Frame>>()
                .iter(app.world())
                .next()
                .is_none()
        );
        assert_eq!(
            paper(&mut app),
            prior_projection,
            "restore even before keys come up"
        );
        assert!(!app.world().contains_resource::<OwnsControls>());
        let motion = app.world().resource::<Motion>();
        assert_eq!(
            (
                motion.exact_position(),
                motion.moves(),
                motion.last_move_text().map(str::to_owned),
                motion.ink.revision()
            ),
            before
        );
    }
}
