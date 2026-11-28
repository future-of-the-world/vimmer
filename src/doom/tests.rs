use super::*;
use crate::{
    Preferences,
    buffer_tests::{paste, with_clipboard},
    map_view::MapState,
    motion::{Motion, MotionMode},
    tests::{advance, mode_app, tap, window_mut},
};

fn app() -> App {
    let mut app = with_clipboard(mode_app(Mode::Palette));
    app.world_mut().spawn(Camera2d);
    app.init_resource::<Assets<Image>>().add_plugins(plugin);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    advance(&mut app, 0.0);
    app
}

#[test]
fn only_exact_interactive_pastes_launch() {
    let mut app = app();
    for key in [
        KeyCode::KeyG,
        KeyCode::KeyD,
        KeyCode::KeyO,
        KeyCode::KeyO,
        KeyCode::KeyM,
        KeyCode::KeyG,
    ] {
        tap(&mut app, &[key]);
        assert!(!app.world().contains_resource::<Session>());
    }
    for text in ["doom\n", "Doom", "g doom g", " doom", "jdoom"] {
        paste(&mut app, text);
        assert!(!app.world().contains_resource::<Session>());
    }
    // URL/startup script playback deliberately bypasses the clipboard ingress.
    app.world_mut().resource_mut::<TextBuffer>().paste("doom");
    advance(&mut app, 0.05);
    assert!(!app.world().contains_resource::<Session>());
    assert!(app.world().resource::<Assets<Image>>().is_empty());
}

#[test]
fn modal_controls_restore_the_canvas_and_every_paste_gets_a_fresh_game() {
    let mut app = app();
    paste(&mut app, "'lj");
    let motion = app.world().resource::<Motion>();
    let before = (
        motion.exact_position(),
        motion.moves(),
        motion.last_move_text().map(str::to_owned),
        motion.ink.revision(),
    );
    let camera = app
        .world_mut()
        .query_filtered::<Entity, With<Camera2d>>()
        .single(app.world())
        .unwrap();
    let mut first = None;
    for (trigger, fullmap) in [("doom", false), ("gdoomg", true)] {
        app.world_mut().resource_mut::<MapState>().active = fullmap;
        paste(&mut app, trigger);
        let initial = app.world().resource::<Session>().play.pixels().to_vec();
        assert_eq!(initial.len(), 320 * 200 * 4);
        if let Some(first) = &first {
            assert_eq!(&initial, first);
        } else {
            first = Some(initial.clone());
        }
        assert_eq!(
            app.world().get::<RenderLayers>(camera),
            Some(&RenderLayers::layer(1))
        );
        // Held Vimmer shortcuts, pointer input and even another script paste belong to Doom.
        for key in [
            KeyCode::KeyW,
            KeyCode::ArrowRight,
            KeyCode::KeyM,
            KeyCode::Tab,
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
        assert_ne!(app.world().resource::<Session>().play.pixels(), initial);
        assert!(!app.world().resource::<Preferences>().muted);
        assert!(!app.world().resource::<Preferences>().controls_hidden);
        assert!(!app.world().resource::<TextBuffer>().pending());
        assert_eq!(app.world().resource::<MapState>().active, fullmap);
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
        assert!(app.world().get::<RenderLayers>(camera).is_none());
        assert!(app.world().resource::<Assets<Image>>().is_empty());
        assert!(
            app.world_mut()
                .query_filtered::<Entity, With<screen::Frame>>()
                .iter(app.world())
                .next()
                .is_none()
        );
        assert!(
            app.world().contains_resource::<OwnsControls>(),
            "wait for held game keys"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release_all();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release_all();
        advance(&mut app, 0.05);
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
        assert_eq!(app.world().resource::<MapState>().active, fullmap);
    }
    // Normal input really is resumed, not just the presentation.
    tap(&mut app, &[KeyCode::KeyK]);
    assert_eq!(app.world().resource::<Motion>().moves(), before.1 + 1);
}
