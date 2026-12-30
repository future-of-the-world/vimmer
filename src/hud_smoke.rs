//! Opt-in real-window HUD regression: resize, render, and read back each island.

use super::{CounterInkIndicator, Group, INK_DOT_RADIUS, INK_INDICATOR_RADIUS, Island, PAPER};
use crate::{
    Preferences,
    game::{Game, Mode},
    level::Levels,
    minimap,
    mission::Mission,
    motion::{Direction, Motion},
    scene,
};
use bevy::{
    app::AppExit,
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    window::PrimaryWindow,
};
use std::path::PathBuf;

#[derive(Resource, Default)]
pub struct Smoke {
    pub directory: Option<PathBuf>,
    case: usize,
    frame: u32,
    total_frames: u32,
    pending: bool,
    captured: bool,
    rapid_captures: u32,
    last_capture_frame: Option<u32>,
    expected_rows: Vec<(Group, Rect)>,
    ink_dot_position: Option<Vec2>,
    hidden_map: Option<Vec<[u8; 4]>>,
    minimap_footer_rows: Vec<f32>,
}

pub fn inactive(smoke: Res<Smoke>) -> bool {
    smoke.directory.is_none()
}

const STATIC_CASES: usize = 10;
const RAPID_FRAMES: u32 = 12;
const WARMUP_FRAMES: u32 = 60;

fn transition_case(case: usize) -> bool {
    (STATIC_CASES..STATIC_CASES + 3).contains(&case)
}

const SIZES: [Vec2; 16] = [
    Vec2::new(960.0, 640.0),
    Vec2::new(440.0, 320.0),
    Vec2::new(759.0, 640.0),
    Vec2::new(760.0, 640.0),
    Vec2::new(960.0, 640.0),
    Vec2::new(1280.0, 900.0),
    Vec2::new(440.0, 900.0),
    Vec2::new(960.0, 640.0),
    Vec2::new(440.0, 320.0),
    Vec2::new(440.0, 320.0),
    Vec2::new(960.0, 640.0),
    Vec2::new(440.0, 320.0),
    Vec2::new(1280.0, 900.0),
    Vec2::new(960.0, 640.0),
    Vec2::new(960.0, 640.0),
    Vec2::new(960.0, 640.0),
];

#[allow(clippy::too_many_arguments)]
pub fn drive(
    mut smoke: ResMut<Smoke>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut game: ResMut<Game>,
    levels: Res<Levels>,
    mut motion: ResMut<Motion>,
    mut mission: ResMut<Mission>,
    mut prefs: ResMut<Preferences>,
    mut exit: MessageWriter<AppExit>,
) {
    if smoke.directory.is_none() {
        return;
    }
    smoke.total_frames += 1;
    assert!(smoke.total_frames < 4000, "HUD smoke timed out");
    if smoke.captured {
        smoke.case += 1;
        smoke.frame = 0;
        smoke.pending = false;
        smoke.captured = false;
        smoke.rapid_captures = 0;
        smoke.last_capture_frame = None;
    }
    if smoke.case == SIZES.len() {
        info!(
            "Vimmer HUD smoke passed: 13 static + 36 transition GPU captures, including hide/restore and unchanged minimap"
        );
        exit.write(AppExit::Success);
        return;
    }
    if transition_case(smoke.case) && smoke.pending {
        // Only one window readback in flight: preserve this transition until
        // its image arrives, then change labels for the next captured frame.
        return;
    }
    let size = SIZES[smoke.case];
    if smoke.frame == 0 {
        window.resolution.set(size.x, size.y);
        let mode = match smoke.case {
            0 | 13 => Mode::Hub,
            4 | 5 | 14 | 15 => Mode::Level(levels.0.len() - 1),
            _ => Mode::Journey,
        };
        game.enter(mode, &levels, &mut motion, &mut mission);
        prefs.motion = if smoke.case == 15 {
            crate::motion::MotionMode::None
        } else {
            crate::motion::MotionMode::from_reduced(smoke.case.is_multiple_of(2))
        };
        prefs.controls_hidden = matches!(smoke.case, 13 | 14);
        if smoke.case == 1 || smoke.case == 6 {
            motion.cell = [123_456, -987_654];
            mission.target = [-234_567, 876_543];
            motion.add_speed(u32::MAX);
            assert_eq!(motion.cycle_repeats(), crate::motion::MAX_COUNTER);
        }
        if smoke.case == 2 {
            // Capture the widest fractional counter alongside the fixed F note.
            motion.add_speed(u32::MAX);
            motion.subtract_half();
            assert_eq!(motion.distance_label(), "998.5");
        }
        let map = minimap::panel(size, 0, mode);
        let (_, bias) = minimap::movement_frame(size, map);
        motion.set_camera_bias(bias);
        if smoke.case == 7 {
            // Cycle boundaries alone do not count as recorded moves.
            motion.hold_input(true, true);
            motion.tick(0.0, &[], [false; 4], true, prefs.motion.reduced(), size);
            for _ in 0..12 {
                motion.cycle_input(true, false, Vec::new());
                motion.tick(0.0, &[], [false; 4], true, prefs.motion.reduced(), size);
            }
            assert_eq!(motion.cycle_depth(), 12);
            assert_eq!(motion.hold_label(), "g / recording");
            assert_eq!(motion.g_hint(), "g / close cycle");
        }
        if (8..STATIC_CASES).contains(&smoke.case) {
            // The origin's horizontal lane is always clear in Journey. Keep the
            // production world meshes while exercising four-digit status counts.
            assert_eq!(motion.cell, [0, 0]);
            motion.hold_input(true, true);
            motion.tick(0.0, &[], [false; 4], true, prefs.motion.reduced(), size);
            for _ in 0..1024 {
                motion.tick(
                    0.0,
                    &[Direction::Right],
                    [false; 4],
                    true,
                    prefs.motion.reduced(),
                    size,
                );
            }
            assert_eq!(motion.hold_label(), "g / recorded 1024");
            if smoke.case == 9 {
                motion.hold_input(false, false);
                motion.tick(0.0, &[], [false; 4], true, prefs.motion.reduced(), size);
                assert_eq!(motion.hold_label(), "g / playing 1024");
            }
        }
    }
    if transition_case(smoke.case) {
        // Exercise the real recording/cycle state transitions without OS focus
        // timing. M/R labels change too; all four rows must resize in sync with
        // their transforms, not render old geometry at the new center.
        let phase = smoke.frame % 4;
        motion.hold_input(phase != 3, phase == 0);
        motion.cycle_input(phase == 1, phase == 2, Vec::new());
        prefs.muted = smoke.frame.is_multiple_of(2);
        prefs.motion = match (smoke.frame / 2) % 3 {
            0 => crate::motion::MotionMode::Full,
            1 => crate::motion::MotionMode::Reduced,
            _ => crate::motion::MotionMode::None,
        };
        prefs.controls_hidden = matches!(smoke.frame % 8, 4 | 5);
        motion.tick(0.0, &[], [false; 4], true, prefs.motion.reduced(), size);
    }
    smoke.frame += 1;
}

// Request a readback in Update, then measure its expected rectangles after this
// frame's HUD layout. Freeze the fixture until the asynchronous image arrives.
pub fn capture(
    mut smoke: ResMut<Smoke>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    game: Res<Game>,
    mut commands: Commands,
) {
    let Some(directory) = smoke.directory.clone() else {
        return;
    };
    if smoke.case == SIZES.len() || smoke.frame < WARMUP_FRAMES {
        return;
    }
    let rapid = transition_case(smoke.case);
    if smoke.pending
        || smoke.last_capture_frame == Some(smoke.frame)
        || (rapid && smoke.frame >= WARMUP_FRAMES + RAPID_FRAMES)
    {
        return;
    }
    let size = SIZES[smoke.case];
    assert_eq!(
        motion.moves(),
        u64::from(smoke.case == 9),
        "HUD resizing must not spend movement beyond the fixture's initial batch"
    );
    smoke.pending = true;
    smoke.last_capture_frame = Some(smoke.frame);
    let case = smoke.case;
    smoke.expected_rows.clear();
    let frame = smoke.frame;
    let hidden = prefs.controls_hidden;
    let mode = game.mode;
    let return_visible = game.can_return_to_hub();
    let counter_draws_ink = motion.counter_draws_ink();
    let cycle_visible = !hidden && motion.recording();
    let end_visible = cycle_visible && motion.has_nested_cycle();
    let map = minimap::panel(size, prefs.minimap_size, mode);
    let filename = if rapid {
        format!("{case}-{}x{}-frame-{frame}.png", size.x, size.y)
    } else {
        format!("{case}-{}x{}.png", size.x, size.y)
    };
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(directory.join(filename)))
        .observe(
            move |event: On<ScreenshotCaptured>, mut smoke: ResMut<Smoke>| {
                assert_eq!(
                    smoke.expected_rows.len(),
                    if hidden {
                        0
                    } else {
                        Group::ALL.len()
                            - 2 // Canvas-only ink and clear notes.
                            - usize::from(!return_visible)
                            - 2 * usize::from(mode == Mode::Hub)
                            - usize::from(!cycle_visible)
                            - usize::from(!end_visible)
                    }
                );
                verify_pixels(
                    &event.image,
                    size,
                    &smoke.expected_rows,
                    cycle_visible,
                    hidden,
                    (mode, return_visible),
                    smoke
                        .ink_dot_position
                        .map(|point| (point, counter_draws_ink)),
                );
                if let Some(map) = map {
                    assert_eq!(
                        smoke.minimap_footer_rows.len(),
                        if mode.has_mission() { 2 } else { 1 }
                    );
                    verify_minimap_footer(
                        &event.image,
                        size,
                        map,
                        hidden,
                        &smoke.minimap_footer_rows,
                    );
                }
                if case == 14 || case == 15 {
                    let map = map.expect("Labyrinth minimap stays available with controls hidden");
                    let image = &event.image;
                    // Footer text intentionally changes; grid, rulers and panel
                    // above the footer must remain pixel-identical.
                    let first_y = smoke
                        .minimap_footer_rows
                        .iter()
                        .copied()
                        .fold(0.0_f32, f32::max)
                        + 6.0;
                    let pixels: Vec<_> = (first_y.ceil() as usize..map.height() as usize)
                        .step_by(4)
                        .flat_map(|y| {
                            (0..map.width() as usize).step_by(4).map(move |x| {
                                sample(image, size, map.min + Vec2::new(x as f32, y as f32))
                            })
                        })
                        .collect();
                    if case == 14 {
                        smoke.hidden_map = Some(pixels);
                    } else {
                        assert_eq!(
                            smoke.hidden_map.as_ref(),
                            Some(&pixels),
                            "Tab changed minimap grid/ruler pixels"
                        );
                    }
                }
                if rapid {
                    smoke.pending = false;
                    smoke.rapid_captures += 1;
                    smoke.captured = smoke.rapid_captures == RAPID_FRAMES;
                } else {
                    smoke.captured = true;
                }
                info!("HUD island GPU capture passed: case {case}, frame {frame}, {size:?}");
            },
        );
}

// Current-frame geometry, not the preceding frame's widths. This also runs on
// the first changed frame, which is where the old mesh/transform mismatch lived.
pub fn measure(
    mut smoke: ResMut<Smoke>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    game: Res<Game>,
    islands: Query<&Island>,
    minimap_nodes: Query<(&minimap::Node, &Transform)>,
    indicator: Single<(&Transform, &Visibility), With<CounterInkIndicator>>,
) {
    if !smoke.pending {
        return;
    }
    let (transform, visibility) = *indicator;
    assert_eq!(
        *visibility,
        if !prefs.controls_hidden {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    );
    let camera = motion.pose(prefs.motion.reduced()).camera;
    smoke.ink_dot_position =
        (!prefs.controls_hidden).then(|| transform.translation.truncate() - camera);
    smoke.minimap_footer_rows.clear();
    if let Some(map) = minimap::panel(SIZES[smoke.case], prefs.minimap_size, game.mode) {
        for (node, t) in &minimap_nodes {
            if matches!(node, minimap::Node::Hint)
                || (game.mode.has_mission() && matches!(node, minimap::Node::Target))
            {
                smoke
                    .minimap_footer_rows
                    .push(t.translation.y - camera.y - map.min.y);
            }
        }
    }
    if prefs.controls_hidden {
        assert!(islands.iter().all(|island| island.rectangle.is_none()));
        smoke.expected_rows.clear();
        return;
    }
    smoke.expected_rows = islands
        .iter()
        .filter_map(|island| {
            if matches!(island.group, Group::ClearInk | Group::Pen)
                || (island.group == Group::HubReturn && !game.can_return_to_hub())
                || (matches!(island.group, Group::Mission | Group::Clock) && game.mode == Mode::Hub)
            {
                assert!(
                    island.rectangle.is_none(),
                    "unavailable {:?} HUD row must not have paper",
                    island.group
                );
                None
            } else if matches!(island.group, Group::Cycle | Group::EndCycle) {
                let visible = motion.recording()
                    && (island.group != Group::EndCycle || motion.has_nested_cycle());
                assert_eq!(island.rectangle.is_some(), visible);
                island.rectangle.map(|rectangle| (island.group, rectangle))
            } else {
                Some((
                    island.group,
                    island.rectangle.unwrap_or_else(|| {
                        panic!("visible {:?} HUD row must have paper", island.group)
                    }),
                ))
            }
        })
        .collect();
    let counter = smoke
        .expected_rows
        .iter()
        .find(|(g, _)| *g == Group::Counter)
        .unwrap()
        .1;
    let charging = smoke
        .expected_rows
        .iter()
        .find(|(g, _)| *g == Group::Charging)
        .unwrap()
        .1;
    assert!(counter.size().x < charging.size().x * 0.25);
    assert!(counter.min.y > charging.max.y);
}

fn sample(image: &Image, size: Vec2, point: Vec2) -> [u8; 4] {
    let physical = image.size().as_vec2();
    let p =
        (Vec2::new(point.x + size.x * 0.5, size.y * 0.5 - point.y) * physical / size).as_uvec2();
    image
        .get_color_at(p.x, p.y)
        .expect("screenshot pixel")
        .to_srgba()
        .to_u8_array()
}

fn verify_minimap_footer(image: &Image, size: Vec2, map: Rect, hidden: bool, rows: &[f32]) {
    for &center_y in rows {
        let mut ink = 0;
        for y in -6..=6 {
            for x in 10..map.width() as i32 - 8 {
                let color = sample(
                    image,
                    size,
                    map.min + Vec2::new(x as f32, center_y + y as f32),
                );
                if (0..3).all(|i| color[i].abs_diff([0x42, 0x49, 0x40][i]) <= 3) {
                    ink += 1;
                }
            }
        }
        if hidden {
            assert_eq!(ink, 0, "hidden minimap footer line at {center_y} rendered");
        } else {
            assert!(ink > 5, "minimap footer line at {center_y} did not restore");
        }
    }
}

fn verify_pixels(
    image: &Image,
    size: Vec2,
    rows: &[(Group, Rect)],
    cycle_visible: bool,
    hidden: bool,
    (mode, return_visible): (Mode, bool),
    ink_dot: Option<(Vec2, bool)>,
) {
    let footer = scene::FooterLayout::new(size, mode, return_visible);
    let pixel = |point| sample(image, size, point);
    assert_eq!(pixel(Vec2::ZERO)[3], 255, "blank/incomplete GPU readback");
    let near = |a: [u8; 4], b: [u8; 4]| (0..3).all(|i| a[i].abs_diff(b[i]) <= 3);
    if let Some((position, draws_ink)) = ink_dot {
        let center = if draws_ink {
            crate::art::BODY_INK
        } else {
            PAPER
        };
        assert!(
            near(pixel(position), center.to_srgba().to_u8_array()),
            "ink dot must match the visible counter ink state"
        );
        let rim = position
            + Vec2::X * ((INK_DOT_RADIUS + INK_INDICATOR_RADIUS) * 0.5 * scene::ui_scale(size));
        assert!(
            near(pixel(rim), PAPER.to_srgba().to_u8_array()),
            "ink indicator must have the same paper color as the counter"
        );
    }
    if hidden {
        // Paper is exclusive to controls, so any surviving keycap/backing in a
        // reserved HUD slot is a failure. Check every row, not only footer text.
        let scale = scene::ui_scale(size);
        for group in Group::ALL
            .into_iter()
            .filter(|g| !matches!(g, Group::ClearInk | Group::Pen))
            .filter(|g| *g != Group::HubReturn || return_visible)
        {
            let slot = group.slot(size, mode, &footer, mode == Mode::Canvas);
            let mut y = slot.min.y + 2.0 * scale;
            while y < slot.max.y - 2.0 * scale {
                let mut x = slot.min.x + 2.0 * scale;
                while x < slot.max.x - 2.0 * scale {
                    let color = pixel(Vec2::new(x, y));
                    assert!(
                        !near(color, PAPER.to_srgba().to_u8_array()),
                        "hidden {group:?} paper rendered"
                    );
                    assert!(
                        !near(color, super::KEYCAP.to_srgba().to_u8_array()),
                        "hidden {group:?} keycap rendered"
                    );
                    x += 1.0;
                }
                y += 1.0;
            }
        }
    }
    let end_visible = rows.iter().any(|(group, _)| *group == Group::EndCycle);
    let unused = if !cycle_visible {
        vec![footer.row(4), footer.row(3)]
    } else if !end_visible {
        // The nesting note returns to the lower row after closing the last
        // nested cycle; its old backing and text must disappear.
        vec![footer.row(4)]
    } else {
        Vec::new()
    };
    {
        let scale = scene::ui_scale(size);
        for origin in unused {
            for y in -6..=6 {
                for x in -2..24 {
                    let color = pixel(origin + Vec2::new(x as f32, y as f32) * scale);
                    assert!(
                        !near(color, PAPER.to_srgba().to_u8_array()),
                        "hidden recording hint paper rendered"
                    );
                    assert!(
                        !near(color, [0x42, 0x49, 0x40, 255]),
                        "hidden recording hint text rendered"
                    );
                }
            }
        }
    }
    let background = PAPER.to_srgba().to_u8_array();
    let foreground = crate::INK.to_srgba().to_u8_array();
    for &(group, slot) in rows {
        if matches!(
            group,
            Group::Hold | Group::Cycle | Group::EndCycle | Group::Controls | Group::Sound
        ) {
            let scale = scene::ui_scale(size);
            let inside = pixel(Vec2::new(slot.min.x + 1.5 * scale, slot.center().y));
            let outside = pixel(Vec2::new(slot.min.x - 2.0 * scale, slot.center().y));
            let paper = PAPER.to_srgba().to_u8_array();
            assert!(
                near(inside, paper),
                "{group:?}: left edge jumped right: {inside:?}"
            );
            assert!(
                !near(outside, paper),
                "{group:?}: left edge jumped left: {outside:?}"
            );
        }
        let paper = pixel(Vec2::new(
            slot.center().x,
            slot.max.y - scene::ui_scale(size),
        ));
        assert!(
            near(paper, background),
            "{group:?}: wrong card color, got {paper:?}"
        );
        let mut ink = 0;
        let min = slot.min + Vec2::splat(2.0 * scene::ui_scale(size));
        let max = slot.max - Vec2::splat(2.0 * scene::ui_scale(size));
        let mut y = min.y;
        while y < max.y {
            let mut x = min.x;
            while x < max.x {
                if near(pixel(Vec2::new(x, y)), foreground) {
                    ink += 1;
                }
                x += 0.5;
            }
            y += 0.5;
        }
        assert!(ink > 5, "{group:?}: text/icons did not render on the card");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        asset::RenderAssetUsages,
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    };

    #[test]
    #[should_panic(expected = "blank/incomplete GPU readback")]
    fn hidden_controls_checks_reject_transparent_captures() {
        let image = Image::new_fill(
            Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0, 0, 0, 0],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        verify_pixels(
            &image,
            Vec2::splat(4.0),
            &[],
            false,
            true,
            (Mode::Hub, false),
            None,
        );
    }
}
