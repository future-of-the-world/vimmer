//! Opt-in real-window pixel regression for K -> J ink and half-cell interruption.
//! Normal-map probes include public-tip crosshairs and Palette up/down poses.
//! Freeze deterministic motion poses, then inspect actual GPU readbacks. This
//! tests rendering, not OS keyboard delivery or a human judgment of motion feel.

use crate::{
    Preferences,
    game::{Game, Mode},
    level::Levels,
    minimap,
    mission::Mission,
    motion::{Direction, Motion, MotionMode, STEP_SECONDS},
};
use bevy::{
    app::AppExit,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    window::PrimaryWindow,
};
use std::path::PathBuf;

const NAMES: [&str; 41] = [
    "circle",
    "up-half",
    "up",
    "return-half",
    "return",
    "interrupt-before-midpoint",
    "interrupt-at-midpoint",
    "interrupt-after-midpoint",
    "interrupt-at-endpoint",
    "minimap-cardinal-half",
    "minimap-diagonal-half",
    "minimap-boost-mid",
    "minimap-boost-late",
    "minimap-reduced",
    "minimap-pan-95",
    "minimap-pan-975",
    "minimap-pan-99",
    "minimap-pan-999",
    "minimap-pan-arrival",
    "half-cell-cardinal-settled",
    "whole-from-half-cell-settled",
    "half-cell-diagonal-settled",
    "half-cell-diagonal-reduced",
    "half-counter-499-5",
    "whole-from-half-cell-midflight",
    "half-counter-0-5",
    "none-live-endpoint",
    "none-fractional-batch-endpoint",
    "none-closed-detour-camera",
    "none-large-cycle-private",
    "none-large-cycle-committed",
    "trace-reset-journey",
    "palette-up-midflight",
    "palette-up-landing",
    "palette-return-midflight",
    "palette-return-landing",
    "fullmap-live-crossing",
    "fullmap-interrupted-crossing",
    "fullmap-half-retrace",
    "fullmap-clear-layers",
    "fullmap-none-publication",
];
const NONE: [bool; 4] = [false; 4];
const VIEW: Vec2 = Vec2::splat(10_000.0); // Hold the camera fixed for pixel comparisons.

#[derive(Resource, Default)]
pub struct Smoke {
    pub directory: Option<PathBuf>,
    pub offscreen: bool,
    case: usize,
    frame: u32,
    total: u32,
    pending: bool,
    captured: bool,
    silhouette: Option<Vec<Option<(i32, i32)>>>,
    face_heights: Vec<f32>,
}

fn advance_pose(motion: &mut Motion, seconds: f32, reduced: bool) {
    let mut remaining = seconds;
    while remaining > 0.0 {
        let dt = remaining.min(1.0 / 120.0);
        motion.tick(dt, &[], NONE, true, reduced, VIEW);
        remaining -= dt;
    }
}

pub fn inactive(smoke: Res<Smoke>) -> bool {
    smoke.directory.is_none()
}

#[allow(clippy::too_many_arguments)]
pub fn drive(
    mut smoke: ResMut<Smoke>,
    mut motion: ResMut<Motion>,
    mut prefs: ResMut<Preferences>,
    mut exit: MessageWriter<AppExit>,
    mut game: ResMut<Game>,
    levels: Res<Levels>,
    mut mission: ResMut<Mission>,
    mut map: ResMut<crate::map_view::MapState>,
) {
    if smoke.directory.is_none() {
        return;
    }
    smoke.total += 1;
    assert!(smoke.total < 1000, "ink smoke timed out");
    if smoke.captured {
        smoke.case += 1;
        smoke.frame = 0;
        smoke.pending = false;
        smoke.captured = false;
    }
    if smoke.case == NAMES.len() {
        let heights = &smoke.face_heights;
        assert!(
            heights[2] > heights[3] + 30.0 && heights[3] > heights[4] + 30.0,
            "face must travel down through unchanged ink: {heights:?}"
        );
        assert!(
            heights[6] > heights[5] + 25.0
                && (heights[6] - (heights[0] + heights[2]) * 0.5).abs() < 1.0,
            "early interruption must snap forward to the midpoint: {heights:?}"
        );
        assert!(
            heights[8] > heights[7] + 25.0 && (heights[8] - heights[2]).abs() < 1.0,
            "interruption past the midpoint must snap to the endpoint: {heights:?}"
        );
        info!(
            "ink smoke: circle, retracing, interruption, half-cell/None landings and synchronized minimap markers/crosshairs and Palette up/down and fullmap live/crossing/clear/atomic poses verified; face heights {heights:?}"
        );
        exit.write(AppExit::Success);
        return;
    }
    if smoke.frame == 0 {
        prefs.motion = crate::motion::MotionMode::from_reduced(false);
        match smoke.case {
            0 => motion.focused = true,
            1 | 3 => {
                let direction = if smoke.case == 1 {
                    Direction::Up
                } else {
                    Direction::Down
                };
                motion.tick(0.0, &[direction], NONE, true, false, VIEW);
                motion.tick(STEP_SECONDS * 0.5, &[], NONE, true, false, VIEW);
            }
            2 | 4 => {
                motion.tick(STEP_SECONDS * 0.5, &[], NONE, true, false, VIEW);
            }
            5 | 7 => {
                *motion = Motion::new(motion.terrain().clone());
                motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
                let elapsed = if smoke.case == 5 { 0.06 } else { 0.51 };
                motion.tick(STEP_SECONDS * elapsed, &[], NONE, true, false, VIEW);
            }
            6 | 8 => {
                motion.interrupt();
                let expected = if smoke.case == 6 { [0, 1] } else { [0, 2] };
                assert_eq!(
                    motion.position(),
                    crate::world::Position::default().advance(expected)
                );
                assert!(!motion.moving() && !motion.replaying());
            }
            9..=11 | 13 => {
                // Independent real-map fixtures. Journey's origin lane is clear
                // for the full capped boost; keep production terrain rendering.
                game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                *mission = Mission::fixed([4, 0]);
                if smoke.case == 11 {
                    motion.add_speed(998);
                }
                if smoke.case == 13 {
                    motion.add_speed(5);
                }
                prefs.motion = crate::motion::MotionMode::from_reduced(smoke.case == 13);
                let presses: &[Direction] = if smoke.case == 10 {
                    &[Direction::Right, Direction::Up]
                } else {
                    &[Direction::Right]
                };
                motion.tick(0.0, presses, NONE, true, prefs.motion.reduced(), VIEW);
                let phase = if smoke.case == 11 { 0.4 } else { 0.5 };
                let seconds = motion.step_seconds() * phase;
                advance_pose(&mut motion, seconds, prefs.motion.reduced());
            }
            12 => {
                let seconds = motion.step_seconds() * 0.2;
                advance_pose(&mut motion, seconds, false);
            }
            14 => {
                game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                *mission = Mission::fixed([999, 0]);
                motion.add_speed(998);
                motion.tick(0.0, &[Direction::Right], NONE, true, false, VIEW);
                let seconds = motion.step_seconds() * 0.95;
                advance_pose(&mut motion, seconds, false);
            }
            15..=18 => {
                let phase = [0.025, 0.015, 0.009, 0.001][smoke.case - 15];
                let seconds = motion.step_seconds() * phase;
                advance_pose(&mut motion, seconds, false);
                if smoke.case == 18 {
                    assert_eq!(motion.cell, [999, 0]);
                    assert!(!motion.moving());
                }
            }
            19..=25 => {
                game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                *mission = Mission::fixed([4, 0]);
                prefs.motion = crate::motion::MotionMode::from_reduced(smoke.case == 22);
                if matches!(smoke.case, 23 | 25) {
                    if smoke.case == 23 {
                        motion.add_speed(998);
                    }
                    motion.subtract_half();
                    assert_eq!(
                        motion.distance_label(),
                        if smoke.case == 23 { "998.5" } else { "0.5" }
                    );
                } else {
                    motion.subtract_half();
                    let presses: &[Direction] = if smoke.case >= 21 {
                        &[Direction::Left, Direction::Up]
                    } else {
                        &[Direction::Right]
                    };
                    motion.tick(0.0, presses, NONE, true, prefs.motion.reduced(), VIEW);
                    advance_pose(&mut motion, STEP_SECONDS + 0.001, prefs.motion.reduced());
                    if smoke.case == 20 {
                        motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
                        advance_pose(&mut motion, STEP_SECONDS + 0.001, false);
                    }
                    assert!(!motion.moving());
                    assert_eq!(motion.exact_position().half[0], 1);
                    if smoke.case == 24 {
                        motion.tick(0.0, &[Direction::Up], NONE, true, false, VIEW);
                        advance_pose(&mut motion, STEP_SECONDS * 0.5, false);
                    }
                }
            }
            26..=29 => {
                game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                *mission = Mission::fixed([4, 0]);
                prefs.motion = MotionMode::None;
                let view = Vec2::new(960.0, 640.0);
                if smoke.case == 26 || smoke.case == 28 {
                    motion.add_speed(2);
                    assert!(motion.tick_mode(
                        0.0,
                        &[Direction::Right],
                        NONE,
                        true,
                        MotionMode::None,
                        view
                    ));
                    assert_eq!(motion.cell, [3, 0]);
                    assert!(!motion.moving());
                }
                if smoke.case != 26 {
                    let camera = motion.pose(true).camera;
                    motion.hold_input(true, true);
                    motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, view);
                    if smoke.case == 29 {
                        for charge in [3, 999] {
                            motion.add_speed(charge - 1);
                            motion.cycle_input(true, false, Vec::new());
                            motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, view);
                        }
                        motion.tick_mode(
                            0.0,
                            &[Direction::Right],
                            NONE,
                            true,
                            MotionMode::None,
                            view,
                        );
                    } else if smoke.case == 27 {
                        for direction in [Direction::Right, Direction::Up] {
                            motion.subtract_half();
                            motion.tick_mode(0.0, &[direction], NONE, true, MotionMode::None, view);
                        }
                    } else {
                        for direction in [Direction::Right, Direction::Left] {
                            motion.add_speed(8);
                            motion.tick_mode(0.0, &[direction], NONE, true, MotionMode::None, view);
                        }
                    }
                    motion.hold_input(false, false);
                    let sound = motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, view);
                    if smoke.case == 29 {
                        assert!(!sound && motion.replaying());
                        assert_eq!(motion.moves(), 0);
                        assert_eq!(motion.cell, [0, 0]);
                        assert!(motion.landings().is_empty());
                    } else {
                        assert!(sound && !motion.replaying() && !motion.moving());
                        if smoke.case == 27 {
                            assert_eq!(motion.exact_position().half, [1, 1]);
                            assert!(motion.landings().is_empty());
                        } else {
                            assert_eq!(motion.cell, [3, 0]);
                            assert_eq!(motion.pose(true).camera, camera);
                        }
                    }
                }
            }
            30 => {
                prefs.motion = MotionMode::None;
                // Instruction scans and movement share the bounded update budget.
                for _ in 0..20 {
                    motion.tick_mode(
                        0.0,
                        &[],
                        NONE,
                        true,
                        MotionMode::None,
                        Vec2::new(960.0, 640.0),
                    );
                    if !motion.replaying() {
                        break;
                    }
                    assert_eq!(motion.cell, [0, 0]);
                    assert_eq!(motion.moves(), 0);
                    assert!(motion.landings().is_empty());
                }
                assert!(!motion.moving() && !motion.replaying());
                assert_eq!(motion.cell, [2997, 0]);
                assert_eq!(motion.moves(), 1);
            }
            31 => {
                // Re-enter the same map after the long trail. Both render
                // caches must replace the old geometry, even near the origin.
                game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
                *mission = Mission::fixed([4, 0]);
                prefs.motion = MotionMode::None;
                assert_eq!(motion.cell, [0, 0]);
                assert_eq!(motion.ink.revision(), 0);
                assert_eq!(
                    motion.ink.segments([0, 0], [-9, 9, -9, 9]),
                    vec![(Vec2::ZERO, Vec2::ZERO)]
                );
            }
            32 | 34 => {
                if smoke.case == 32 {
                    game.enter(Mode::Palette, &levels, &mut motion, &mut mission);
                }
                let direction = if smoke.case == 32 {
                    Direction::Up
                } else {
                    Direction::Down
                };
                motion.tick(0.0, &[direction], NONE, true, false, VIEW);
                advance_pose(&mut motion, STEP_SECONDS * 0.5, false);
                assert!(motion.moving());
            }
            33 | 35 => {
                advance_pose(&mut motion, STEP_SECONDS * 0.5 + 0.00001, false);
                assert!(!motion.moving());
                assert_eq!(motion.cell, if smoke.case == 33 { [0, 1] } else { [0, 0] });
                assert_eq!(game.mode, Mode::Palette);
            }
            36 => {
                game.enter(Mode::Palette, &levels, &mut motion, &mut mission);
                motion.ink.record([-5, 0], [10, 0]);
                motion.cell = [-4, -4];
                motion.add_speed(7);
                motion.tick(
                    0.0,
                    &[Direction::Right, Direction::Up],
                    NONE,
                    true,
                    false,
                    VIEW,
                );
                let duration = motion.step_seconds();
                advance_pose(&mut motion, duration * 0.76, false);
                assert!(motion.moving() && motion.trace_tip([0, 0]).is_some());
                map.active = true;
            }
            37 => {
                motion.interrupt();
                map.framing = crate::map_view::Framing::Inspect;
                assert!(motion.trace_tip([0, 0]).is_none());
            }
            38 => {
                motion.add_speed(3);
                motion.tick(
                    0.0,
                    &[Direction::Left, Direction::Down],
                    NONE,
                    true,
                    false,
                    VIEW,
                );
                let duration = motion.step_seconds();
                advance_pose(&mut motion, duration * 0.9, false);
                assert!(motion.trace_tip([0, 0]).is_some());
            }
            39 => {
                motion.clear_ink();
                assert!(motion.ink.segments([0, 0], [-10, 10, -10, 10]).is_empty());
                assert_eq!(motion.cell, [-1, -1]);
            }
            40 => {
                prefs.motion = MotionMode::None;
                motion.hold_input(true, true);
                for direction in [
                    Direction::Right,
                    Direction::Up,
                    Direction::Left,
                    Direction::Down,
                ] {
                    motion.tick(0.0, &[direction], NONE, true, true, VIEW);
                }
                motion.hold_input(false, false);
                motion.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
                assert!(!motion.moving() && !motion.replaying());
                assert_eq!(motion.cell, [-1, -1]);
            }
            _ => unreachable!(),
        }
    }
    smoke.frame += 1;
}

pub fn capture(
    mut commands: Commands,
    mut smoke: ResMut<Smoke>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<&bevy::camera::RenderTarget, With<Camera2d>>,
) {
    // Late-boost landmark captures check the first changed render frame, not
    // only a warmed-up image that could hide a one-frame extraction mismatch.
    let warmup = if smoke.case >= 14 { 1 } else { 30 };
    if smoke.directory.is_none()
        || smoke.pending
        || smoke.frame < warmup
        || smoke.case >= NAMES.len()
    {
        return;
    }
    smoke.pending = true;
    let case = smoke.case;
    let size = Vec2::new(window.width(), window.height());
    let path = smoke
        .directory
        .as_ref()
        .unwrap()
        .join(format!("{}.png", NAMES[case]));
    commands
        .spawn(Screenshot((*camera).clone()))
        .observe(save_to_disk(path))
        .observe(
            move |capture: On<ScreenshotCaptured>,
                  mut smoke: ResMut<Smoke>,
                  motion: Res<Motion>,
                  game: Res<Game>,
                  levels: Res<Levels>,
                  prefs: Res<Preferences>,
                  mission: Res<Mission>,
                  map: Res<crate::map_view::MapState>| {
                if case >= 36 {
                    let ctx = minimap::fullmap::context(
                        Some(&game),
                        Some(&levels),
                        &motion,
                        size,
                        true,
                        0.0,
                    );
                    let p = map.projection(ctx).expect("fullmap pose must be admitted");
                    let point = p.project(crate::world::relative([0, 0], p.origin));
                    assert!(p.content.contains(point));
                    let pixel = (Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y)
                        * capture.image.size().as_vec2()
                        / size)
                        .as_uvec2();
                    let actual = capture
                        .image
                        .get_color_at(pixel.x, pixel.y)
                        .unwrap()
                        .to_srgba()
                        .to_u8_array();
                    let expected = if case == 39 {
                        [0xD4, 0xD6, 0xD1]
                    } else {
                        [0x30, 0x35, 0x32]
                    };
                    assert_eq!(actual[3], 255, "blank fullmap GPU readback");
                    assert!(
                        (0..3).all(|i| actual[i].abs_diff(expected[i]) <= 3),
                        "{}: crossing/clear pixel {actual:?} != {expected:?}",
                        NAMES[case]
                    );
                    smoke.captured = true;
                    return;
                }
                if case >= 9 {
                    minimap::verify_marker_pixels(
                        &capture.image,
                        size,
                        &motion,
                        &game,
                        &levels,
                        &prefs,
                        mission.target,
                    );
                    if case == 31 {
                        let pose = motion.pose(true);
                        // This point was inside the old horizontal body-width
                        // trail, but is now clear floor beyond the spawn circle.
                        let point = Vec2::new(100.0, 30.0) - pose.camera;
                        let pixel = (Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y)
                            * capture.image.size().as_vec2()
                            / size)
                            .as_uvec2();
                        let color = capture
                            .image
                            .get_color_at(pixel.x, pixel.y)
                            .unwrap()
                            .to_srgba()
                            .to_u8_array();
                        assert!(
                            (0..3).all(|i| color[i].abs_diff([0xD4, 0xD6, 0xD1][i]) <= 3),
                            "old world ink survived Journey re-entry: {color:?}"
                        );
                    }
                    smoke.captured = true;
                    return;
                }
                let (silhouette, face_y) = inspect(&capture.image, size);
                let rows = silhouette.iter().filter(|row| row.is_some()).count();
                let expected = [60, 100, 140, 140, 140, 61, 100, 101, 140][case];
                assert!(
                    rows.abs_diff(expected) <= 2,
                    "{}: expected {expected} ink rows, got {rows}",
                    NAMES[case]
                );
                if case == 0 {
                    let width = |y: usize| silhouette[y].map_or(0, |(a, b)| b - a + 1);
                    assert!(
                        width(40) > width(15) + 10,
                        "body must be circular, not square"
                    );
                }
                if case == 2 {
                    smoke.silhouette = Some(silhouette);
                } else if matches!(case, 3 | 4 | 8) {
                    assert_eq!(
                        smoke.silhouette.as_ref().unwrap(),
                        &silhouette,
                        "expected the same whole-cell ink silhouette in {}",
                        NAMES[case]
                    );
                }
                smoke.face_heights.push(face_y);
                smoke.captured = true;
            },
        );
}

/// Scan only the character corridor, outside all HUD/portal artwork. Dark outer
/// extents ignore interior eyes/grin, so a face moving through ink must preserve
/// every row. Eye-white centroid independently proves that the face did move.
fn inspect(image: &Image, size: Vec2) -> (Vec<Option<(i32, i32)>>, f32) {
    let mut rows = Vec::new();
    let mut eye_y = 0.0;
    let mut eyes = 0;
    for y in -40..120 {
        let mut extent = None;
        for x in -40..40 {
            let point = Vec2::new(x as f32, y as f32);
            let p = (Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y)
                * image.size().as_vec2()
                / size)
                .as_uvec2();
            let color = image
                .get_color_at(p.x, p.y)
                .expect("ink screenshot pixel")
                .to_srgba()
                .to_u8_array();
            assert_eq!(color[3], 255, "blank/incomplete ink GPU readback");
            if color[..3].iter().all(|v| *v < 100) {
                let pair = extent.get_or_insert((x, x));
                pair.1 = x;
            }
            if color[0] > 220 && color[1] > 220 && color[2] > 210 {
                eye_y += y as f32;
                eyes += 1;
            }
        }
        rows.push(extent);
    }
    assert!(eyes > 20, "face eyes missing from GPU readback");
    (rows, eye_y / eyes as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::DEFAULT_SEED;
    use bevy::{
        asset::RenderAssetUsages,
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    };

    fn pose_app() -> App {
        let mut app = App::new();
        app.add_message::<AppExit>()
            .insert_resource(Smoke {
                directory: Some(PathBuf::from("unused-headless-fixture")),
                ..default()
            })
            .init_resource::<Motion>()
            .init_resource::<Preferences>()
            .init_resource::<crate::map_view::MapState>()
            .insert_resource(Game::new(DEFAULT_SEED))
            .insert_resource(Levels(Vec::new()))
            .insert_resource(Mission::fixed([4, 0]))
            .add_systems(Update, drive);
        app
    }

    #[test]
    fn active_fullmap_fixtures_reach_crossing_clear_and_atomic_states_without_a_gpu() {
        let mut app = pose_app();
        for case in 36..41 {
            {
                let mut smoke = app.world_mut().resource_mut::<Smoke>();
                smoke.case = case;
                smoke.frame = 0;
            }
            app.update();
            assert_eq!(app.world().resource::<Game>().mode, Mode::Palette);
            assert!(app.world().resource::<crate::map_view::MapState>().active);
        }
    }

    #[test]
    fn no_motion_render_fixtures_reach_their_checked_states_without_a_gpu() {
        let mut app = pose_app();
        for case in 26..32 {
            {
                let mut smoke = app.world_mut().resource_mut::<Smoke>();
                smoke.case = case;
                smoke.frame = 0;
            }
            app.update();
            assert_eq!(
                app.world().resource::<Preferences>().motion,
                MotionMode::None
            );
        }
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.ink.revision(), 0);
        assert!(!motion.replaying());
    }

    #[test]
    fn optional_image_target_preserves_window_backing_scale_and_default_target() {
        use bevy::camera::RenderTarget;
        use bevy::window::WindowResolution;
        for offscreen in [false, true] {
            let mut app = App::new();
            app.init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<ColorMaterial>>()
                .init_resource::<Assets<AudioSource>>()
                .init_resource::<Assets<bevy::text::Font>>()
                .init_resource::<Assets<Image>>()
                .insert_resource(Smoke {
                    offscreen,
                    ..default()
                })
                .add_systems(Startup, crate::setup);
            app.world_mut().spawn((
                Window {
                    resolution: WindowResolution::new(1920, 1280).with_scale_factor_override(2.0),
                    ..default()
                },
                PrimaryWindow,
            ));
            app.update();
            let mut cameras = app
                .world_mut()
                .query_filtered::<(&RenderTarget, &Msaa), With<Camera2d>>();
            let (target, msaa) = cameras.single(app.world()).unwrap();
            assert_eq!(*msaa, Msaa::Sample4);
            let images = app.world().resource::<Assets<Image>>();
            if offscreen {
                let RenderTarget::Image(target) = target else {
                    panic!("missing fixture image target");
                };
                assert_eq!(target.scale_factor, 2.0);
                let image = images.get(&target.handle).unwrap();
                assert_eq!(image.size(), UVec2::new(1920, 1280));
                assert_eq!(
                    image.texture_descriptor.format,
                    TextureFormat::Bgra8UnormSrgb
                );
                assert!(
                    image
                        .texture_descriptor
                        .usage
                        .contains(bevy::render::render_resource::TextureUsages::COPY_SRC)
                );
            } else {
                assert!(matches!(target, RenderTarget::Window(_)));
                assert!(images.is_empty());
            }
        }
    }

    #[test]
    #[should_panic(expected = "blank/incomplete ink GPU readback")]
    fn transparent_captures_are_not_rendering_evidence() {
        let image = Image::new_fill(
            Extent3d {
                width: 960,
                height: 640,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0, 0, 0, 0],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        inspect(&image, Vec2::new(960.0, 640.0));
    }
}
