//! The hidden minimap is a session preference, not a gameplay/ink transition.
use crate::{
    Preferences,
    buffer::TextBuffer,
    game::{Game, Mode},
    level::Levels,
    map_view::{self, Context, Keys, MapPoint, MapScene, MapState},
    minimap::{self, HIDDEN_SIZE},
    mission::Mission,
    motion::{Motion, MotionMode},
    tests::{advance, mode_app, start_recording, tap, window_mut},
};
use bevy::prelude::*;

fn context(seconds: f32) -> Context {
    let scene = Some(MapScene::Palette { revision: 1 });
    Context {
        scene,
        allowed: true,
        seconds,
        content: map_view::layout(Vec2::new(960.0, 640.0), scene),
        player: MapPoint::default(),
    }
}

fn key(index: usize, fresh: bool) -> Keys {
    let mut keys = Keys::default();
    keys.down[index] = true;
    keys.fresh[index] = fresh;
    keys
}

fn hold(state: &mut MapState, preference: &mut i8, index: usize) {
    *preference = state.advance(key(index, true), context(0.0), *preference);
    for _ in 0..4 {
        *preference = state.advance(key(index, false), context(0.25), *preference);
    }
}

#[test]
fn smallest_minus_hold_hides_once_and_a_fresh_plus_restores_without_enlarging() {
    let mut map = MapState::default();
    let mut preference = -1;
    map.advance(Keys::default(), context(0.0), preference);
    preference = map.advance(key(1, true), context(0.0), preference);
    for _ in 0..3 {
        preference = map.advance(key(1, false), context(0.25), preference);
    }
    assert_eq!(preference, -1);
    assert_eq!(map.normal_hint(preference), "hold - / hide map  75%");
    preference = map.advance(key(1, false), context(0.25), preference);
    assert_eq!(preference, HIDDEN_SIZE);
    assert!(!map.active);
    for _ in 0..8 {
        preference = map.advance(key(1, false), context(0.25), preference);
    }
    assert_eq!(preference, HIDDEN_SIZE);
    map.advance(Keys::default(), context(0.0), preference);
    preference = map.advance(key(0, true), context(0.0), preference);
    assert_eq!(preference, -1);
    for _ in 0..8 {
        preference = map.advance(key(0, false), context(0.25), preference);
    }
    assert_eq!(preference, -1);
    assert!(
        !map.active,
        "restoring must not arm fullmap or repeatedly enlarge"
    );
    map.advance(Keys::default(), context(0.0), preference);
    preference = map.advance(key(0, true), context(0.0), preference);
    assert_eq!(preference, 0);
}

#[test]
fn final_shrink_press_can_continue_into_hide_but_short_minus_and_above_minimum_do_not_hide() {
    let mut map = MapState::default();
    let mut preference = 0;
    map.advance(Keys::default(), context(0.0), preference);
    hold(&mut map, &mut preference, 1);
    assert_eq!(preference, HIDDEN_SIZE);
    for start in [-1, 0, 1, 2, 3] {
        let mut map = MapState::default();
        map.advance(Keys::default(), context(0.0), start);
        let after = map.advance(key(1, true), context(0.0), start);
        map.advance(Keys::default(), context(0.0), after);
        assert_eq!(
            map.normal_hint(after),
            if after == -1 {
                "+ / larger   hold - / hide map"
            } else {
                "+ / larger   - / smaller"
            }
        );
        for _ in 0..8 {
            assert_eq!(map.advance(Keys::default(), context(0.25), after), after);
        }
    }
    let mut map = MapState::default();
    let mut preference = 3;
    map.advance(Keys::default(), context(0.0), preference);
    hold(&mut map, &mut preference, 1);
    assert_eq!(
        preference, 2,
        "a held resize above minimum stays one step per press"
    );
}

#[test]
fn hide_requires_fresh_input_after_cancellation_and_conflicts() {
    for gate in 0..6 {
        let mut map = MapState::default();
        map.advance(Keys::default(), context(0.0), -1);
        map.advance(key(1, true), context(0.0), -1);
        map.advance(key(1, false), context(0.25), -1);
        let mut ctx = context(0.0);
        let mut keys = key(1, false);
        match gate {
            0 => ctx.allowed = false,
            1 => ctx.seconds = 0.3,
            2 => ctx.seconds = f32::NAN,
            3 => ctx.seconds = -0.1,
            4 => {
                keys.down[0] = true;
                keys.fresh[0] = true;
            }
            _ => keys = Keys::default(),
        }
        assert_eq!(map.advance(keys, ctx, -1), -1);
        for _ in 0..8 {
            assert_eq!(
                map.advance(key(1, false), context(0.25), -1),
                -1,
                "gate {gate}"
            );
        }
        map.advance(Keys::default(), context(0.0), -1);
        let mut preference = -1;
        hold(&mut map, &mut preference, 1);
        assert_eq!(preference, HIDDEN_SIZE, "gate {gate}");
    }
}

#[test]
fn escape_exit_ignores_a_minus_press_until_released() {
    let mut map = MapState::default();
    map.active = true;
    let mut preference = -1; // Stress the edge even though normal entry needs max.
    map.advance(Keys::default(), context(0.0), preference);
    let mut both = key(2, true);
    both.down[1] = true;
    both.fresh[1] = true;
    preference = map.advance(both, context(0.0), preference);
    assert!(!map.active);
    assert_eq!(preference, -1);
    for _ in 0..8 {
        preference = map.advance(key(1, false), context(0.25), preference);
    }
    assert_eq!(preference, -1);
    map.advance(Keys::default(), context(0.0), preference);
    hold(&mut map, &mut preference, 1);
    assert_eq!(preference, HIDDEN_SIZE);
}

#[test]
fn hidden_preference_has_no_panel_and_resize_only_reveals_on_plus_alone() {
    for size in [
        Vec2::new(440.0, 320.0),
        Vec2::new(960.0, 640.0),
        Vec2::new(2560.0, 1440.0),
    ] {
        let panel = minimap::panel(size, HIDDEN_SIZE, crate::game::Mode::Palette);
        assert!(panel.is_none());
        assert_eq!(
            minimap::movement_frame(size, panel),
            crate::scene::movement_frame(size)
        );
    }
    assert_eq!(minimap::resize(HIDDEN_SIZE, false, false), HIDDEN_SIZE);
    assert_eq!(minimap::resize(HIDDEN_SIZE, false, true), HIDDEN_SIZE);
    assert_eq!(minimap::resize(HIDDEN_SIZE, true, true), HIDDEN_SIZE);
    assert_eq!(minimap::resize(HIDDEN_SIZE, true, false), -1);
    assert_eq!(minimap::resize(-1, false, true), -1);
    let mut map = MapState::default();
    let mut ctx = context(0.0);
    ctx.scene = None;
    map.advance(Keys::default(), ctx, -1);
    map.advance(key(1, true), ctx, -1);
    for _ in 0..8 {
        ctx.seconds = 0.25;
        assert_eq!(map.advance(key(1, false), ctx, -1), -1);
    }
}

fn render_app(mode: Mode) -> App {
    let mut app = mode_app(mode);
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<ColorMaterial>>()
        .add_systems(
            Startup,
            |mut commands: Commands,
             mut meshes: ResMut<Assets<Mesh>>,
             mut materials: ResMut<Assets<ColorMaterial>>| {
                minimap::spawn(&mut commands, &mut meshes, &mut materials);
            },
        )
        .add_systems(
            Update,
            (minimap::fullmap::reconcile, minimap::paint)
                .chain()
                .after(crate::game::update),
        );
    app.world_mut().resource_mut::<Preferences>().minimap_size = -1;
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

fn hide(app: &mut App) {
    press(app, KeyCode::Minus);
    for _ in 0..4 {
        advance(app, 0.25);
    }
    assert_eq!(
        app.world().resource::<Preferences>().minimap_size,
        HIDDEN_SIZE
    );
    release(app, KeyCode::Minus);
}

fn map_visible(app: &mut App) -> bool {
    let mut nodes = app.world_mut().query::<(&minimap::Node, &Transform)>();
    nodes.iter(app.world()).any(|(node, transform)| {
        matches!(node, minimap::Node::Canvas) && transform.scale != Vec3::ZERO
    })
}

#[test]
fn real_hide_and_restore_keep_recording_ink_half_charge_and_gameplay_in_all_modes() {
    for mode in [Mode::Journey, Mode::Level(0), Mode::Palette] {
        let mut app = render_app(mode);
        assert!(map_visible(&mut app));
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        app.world_mut()
            .resource_mut::<Motion>()
            .ink
            .record([0, 0], [2, 2]);
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyS]);
        tap(&mut app, &[KeyCode::KeyF]);
        let position = app.world().resource::<Motion>().exact_position();
        let ink = app
            .world()
            .resource::<Motion>()
            .ink
            .segments([0, 0], [-5, 5, -5, 5]);
        let revision = app.world().resource::<Game>().revision;
        let recording = app.world().resource::<Motion>().hold_label();
        hide(&mut app);
        assert!(!map_visible(&mut app));
        let mut nodes = app
            .world_mut()
            .query_filtered::<&Transform, With<minimap::Node>>();
        assert!(
            nodes
                .iter(app.world())
                .all(|transform| transform.scale == Vec3::ZERO)
        );
        tap(&mut app, &[KeyCode::Equal]);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, -1);
        assert!(map_visible(&mut app));
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.exact_position(), position);
        assert_eq!(motion.ink.segments([0, 0], [-5, 5, -5, 5]), ink);
        assert_eq!(motion.hold_label(), recording);
        assert_eq!(motion.cycle_repeats(), 4);
        assert!(motion.has_fractional_distance());
        assert_eq!(motion.moves(), 0);
        assert_eq!(app.world().resource::<Game>().revision, revision);
        assert!(!app.world().resource::<MapState>().active);
    }
}

#[test]
fn drawing_while_hidden_rebuilds_the_current_ink_on_restore() {
    let mut app = render_app(Mode::Palette);
    app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
    let vertex_count = |app: &mut App| {
        let mut nodes = app.world_mut().query::<(&minimap::Node, &Mesh2d)>();
        let handle = nodes
            .iter(app.world())
            .find(|(node, _)| matches!(node, minimap::Node::Canvas))
            .unwrap()
            .1
            .0
            .clone();
        app.world()
            .resource::<Assets<Mesh>>()
            .get(&handle)
            .unwrap()
            .count_vertices()
    };
    let initial = vertex_count(&mut app);
    hide(&mut app);
    tap(&mut app, &[KeyCode::KeyL]);
    tap(&mut app, &[KeyCode::KeyK]);
    assert_eq!(app.world().resource::<Motion>().cell, [1, 1]);
    assert_eq!(app.world().resource::<Motion>().moves(), 2);
    assert_eq!(
        vertex_count(&mut app),
        initial,
        "hidden panels skip rebuilds, not gameplay"
    );
    tap(&mut app, &[KeyCode::Equal]);
    assert!(map_visible(&mut app));
    assert!(
        vertex_count(&mut app) > initial,
        "new ink must appear rather than a stale cached map"
    );
}

#[test]
fn hidden_is_independent_of_tab_auto_hide_and_scene_resets() {
    let mut app = render_app(Mode::Palette);
    hide(&mut app);
    tap(&mut app, &[KeyCode::Tab]);
    window_mut(&mut app).resolution.set(440.0, 320.0);
    advance(&mut app, 0.0);
    window_mut(&mut app).resolution.set(1280.0, 900.0);
    advance(&mut app, 0.0);
    assert!(!map_visible(&mut app));
    for mode in [Mode::Hub, Mode::Journey, Mode::Level(0), Mode::Palette] {
        app.world_mut()
            .resource_scope(|world, mut game: Mut<Game>| {
                world.resource_scope(|world, levels: Mut<Levels>| {
                    world.resource_scope(|world, mut motion: Mut<Motion>| {
                        game.enter(
                            mode,
                            &levels,
                            &mut motion,
                            &mut world.resource_mut::<Mission>(),
                        );
                    });
                });
            });
        advance(&mut app, 0.0);
        assert_eq!(
            app.world().resource::<Preferences>().minimap_size,
            HIDDEN_SIZE
        );
        assert!(!map_visible(&mut app));
    }
    tap(&mut app, &[KeyCode::Equal]);
    assert!(
        map_visible(&mut app),
        "Tab hides notes, not the restored map"
    );
    assert!(app.world().resource::<Preferences>().controls_hidden);
    let mut nodes = app.world_mut().query::<(&minimap::Node, &Transform)>();
    assert!(
        nodes
            .iter(app.world())
            .filter(|(node, _)| matches!(node, minimap::Node::Hint | minimap::Node::Target))
            .all(|(_, t)| t.scale == Vec3::ZERO)
    );
}

#[test]
fn hide_runs_before_pending_clipboard_early_return_and_requires_focus_and_unmodified_keys() {
    let mut app = render_app(Mode::Palette);
    app.world_mut()
        .resource_mut::<TextBuffer>()
        .paste(&"a".repeat(100_000));
    hide(&mut app);
    assert!(app.world().resource::<TextBuffer>().pending());
    assert_eq!(app.world().resource::<Motion>().moves(), 0);
    tap(&mut app, &[KeyCode::Equal]);
    for gate in 0..3 {
        press(&mut app, KeyCode::Minus);
        advance(&mut app, 0.25);
        match gate {
            0 => window_mut(&mut app).focused = false,
            1 => press(&mut app, KeyCode::SuperLeft),
            _ => press(&mut app, KeyCode::ControlLeft),
        }
        advance(&mut app, 0.0);
        window_mut(&mut app).focused = true;
        release(&mut app, KeyCode::SuperLeft);
        release(&mut app, KeyCode::ControlLeft);
        for _ in 0..8 {
            advance(&mut app, 0.25);
        }
        assert_eq!(app.world().resource::<Preferences>().minimap_size, -1);
        release(&mut app, KeyCode::Minus);
    }
}
