use super::*;
use crate::{
    Preferences,
    buffer_tests::{paste, with_clipboard},
    map_view::ruler_stride,
    motion::{Motion, MotionMode},
    scene::{self, WorldNode},
    tests::{advance, mode_app, tap, window_mut},
};

fn app() -> App {
    let mut app = with_clipboard(mode_app(Mode::Palette));
    app.world_mut().spawn(Camera2d);
    app.init_resource::<Assets<Mesh>>()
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

#[test]
fn only_the_transient_ink_changes_and_exit_restores_the_previous_view() {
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
    let mut first = None;
    for inspect in [false, true] {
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
        assert_eq!(assets(&app), (baseline.0 + 1, baseline.1 + 1));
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
        assert_eq!(ink.color, crate::art::BODY_INK);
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
        assert!(app.world().contains_resource::<OwnsControls>());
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
        assert_eq!(paper(&mut app), prior_projection);
    }
    tap(&mut app, &[KeyCode::KeyK]);
    assert_eq!(app.world().resource::<Motion>().moves(), before.1 + 1);
}
