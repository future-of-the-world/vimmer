//! Opt-in injected-key, real-window fullmap observations (not physical input certification).
use crate::{
    Preferences,
    game::{Game, Mode},
    level::{Level, Levels},
    map_view::MapState,
    mission::Mission,
    motion::{Motion, MotionMode},
    world::{Position, offset},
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
    stage: usize,
    frame: u32,
    elapsed: f32,
    total: u32,
    pending: bool,
    captured: bool,
    frames: Vec<f64>,
    stage_frames: Vec<f64>,
    reports: Vec<String>,
    revision: u64,
    tab_reference: Option<Image>,
    tab_projection: Option<crate::map_view::Projection>,
    frozen_projection: Option<crate::map_view::Projection>,
    minimap_only: bool,
    level_return_only: bool,
    visibility_snapshot: Option<(Position, u64, u64, u64)>,
}
impl Smoke {
    /// Focused Levels return plus Palette single-indicator parity in both views.
    pub fn level_return(directory: PathBuf) -> Self {
        Self {
            directory: Some(directory),
            stage: 38,
            level_return_only: true,
            ..default()
        }
    }

    /// Focused normal-minimap visibility observations without earlier fixtures.
    pub fn minimap_visibility(directory: PathBuf) -> Self {
        Self {
            directory: Some(directory),
            stage: 32,
            minimap_only: true,
            ..default()
        }
    }

    /// Run only Palette stages, without constructing the large Levels fixtures.
    pub fn palette(directory: PathBuf) -> Self {
        Self {
            directory: Some(directory),
            stage: 19,
            ..default()
        }
    }
}

pub(super) fn fixture(width: usize, height: usize, budget: u64) -> Level {
    let mut rows = vec![".".repeat(width); height];
    rows[height - 1].replace_range(0..1, "S");
    rows[0].replace_range(width - 1..width, "T");
    Level::parse(&format!(r#"{{"id":"smoke","name":"Generated {width}x{height}","order":0,"max_moves":{budget},"map":[{}]}}"#,rows.iter().map(|r|format!("\"{r}\"")).collect::<Vec<_>>().join(","))).unwrap()
}
pub(super) fn dense(motion: &mut Motion, bounds: [[i64; 2]; 2]) {
    for half in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        for x in bounds[0][0]..=bounds[1][0] {
            for y in bounds[0][1]..=bounds[1][1] {
                for delta in [[1, 0], [0, 1], [1, 1], [1, -1]] {
                    let end = offset([x, y], delta);
                    if end[0] > bounds[1][0] || end[1] < bounds[0][1] || end[1] > bounds[1][1] {
                        continue;
                    }
                    motion.ink.record_exact(
                        Position { cell: [x, y], half },
                        delta.map(|v| v * 2),
                        0.25,
                    );
                    motion.ink.record_exact(
                        Position { cell: end, half },
                        delta.map(|v| v * -2),
                        0.25,
                    );
                }
            }
        }
    }
}
fn tap(keys: &mut ButtonInput<KeyCode>, key: KeyCode) {
    keys.press(key);
}
#[allow(clippy::too_many_arguments)]
pub fn drive(
    mut smoke: ResMut<Smoke>,
    mut actual_keys: ResMut<ButtonInput<KeyCode>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    mut levels: ResMut<Levels>,
    mut game: ResMut<Game>,
    mut mission: ResMut<Mission>,
    mut motion: ResMut<Motion>,
    mut prefs: ResMut<Preferences>,
    mut map: ResMut<MapState>,
    mut text_buffer: ResMut<crate::buffer::TextBuffer>,
    time: Res<Time<Real>>,
    mut exit: MessageWriter<AppExit>,
) {
    if smoke.directory.is_none() {
        return;
    }
    smoke.total += 1;
    assert!(
        smoke.total < 10_000,
        "fullmap smoke timeout stage {}",
        smoke.stage
    );
    if smoke.captured {
        smoke.stage += 1;
        smoke.frame = 0;
        smoke.pending = false;
        smoke.captured = false;
        smoke.stage_frames.clear();
        smoke.elapsed = 0.0;
    }
    let mut keys = ButtonInput::<KeyCode>::default();
    window.focused = true;
    let end = if smoke.level_return_only {
        50
    } else if smoke.minimap_only {
        38
    } else {
        32
    };
    if smoke.stage == end {
        let mut times = smoke.frames.clone();
        times.sort_by(f64::total_cmp);
        let q = |p: f64| {
            if times.is_empty() {
                f64::NAN
            } else {
                times[((times.len() as f64 * p).ceil() as usize)
                    .saturating_sub(1)
                    .min(times.len() - 1)]
            }
        };
        let kind = if smoke.level_return_only {
            "injected-key Levels/Palette single-indicator held-Escape return smoke"
        } else if smoke.minimap_only {
            "injected-key minimap hide/restore smoke"
        } else {
            "injected-key fullmap smoke"
        };
        let summary = format!(
            "{kind}; optimized dev; AutoVsync; scale factor {}; fullmap-active frame p95={:.3}ms p99={:.3}ms max={:.3}ms; frames={}\n{}\nPhysical keyboard, alternate DPI and universal GPU performance NOT certified. Fixture construction frames excluded from frame distribution.\n",
            window.scale_factor(),
            q(0.95),
            q(0.99),
            q(1.0),
            times.len(),
            smoke.reports.join("\n")
        );
        std::fs::write(
            smoke.directory.as_ref().unwrap().join("observations.txt"),
            &summary,
        )
        .unwrap();
        info!("{summary}");
        exit.write(AppExit::Success);
        return;
    }
    if smoke.frame == 0 {
        prefs.controls_hidden = smoke.minimap_only && smoke.stage == 36;
        prefs.motion = MotionMode::None;
        if matches!(smoke.stage, 38 | 41 | 44 | 47) {
            window.resolution.set(960.0, 640.0);
            let mode = if smoke.stage >= 44 {
                Mode::Palette
            } else {
                Mode::Level(0)
            };
            if mode != Mode::Palette {
                levels.0 = vec![fixture(9, 5, 64)];
            }
            game.enter(mode, &levels, &mut motion, &mut mission);
            prefs.minimap_size = 3;
            map.active = matches!(smoke.stage, 41 | 47);
            text_buffer.paste("glhg"); // One batch lands back on S without exiting.
        }
        if smoke.stage == 32 {
            window.resolution.set(960.0, 640.0);
            game.enter(Mode::Palette, &levels, &mut motion, &mut mission);
            prefs.minimap_size = -1;
            map.active = false;
            text_buffer.paste("gslskg");
        }
        if matches!(smoke.stage, 19 | 23) {
            game.enter(Mode::Palette, &levels, &mut motion, &mut mission);
            map.active = false;
            prefs.minimap_size = 3;
            if smoke.stage == 19 {
                // Four charged sides return exactly to spawn without leaving
                // Palette; the public ink is committed as one recorded batch.
                text_buffer.paste("gslskshsjg");
            }
        }
        if matches!(smoke.stage, 24 | 27) {
            text_buffer.paste("gslskshsjg");
        }
        if matches!(smoke.stage, 25 | 28) {
            smoke.revision = game.revision;
        }
        if smoke.stage == 12 {
            window.resolution.set(960.0, 640.0);
            game.enter(Mode::Journey, &levels, &mut motion, &mut mission);
            prefs.minimap_size = 3;
        }
        if smoke.stage == 0 {
            let index = levels.0.len() - 1;
            game.enter(Mode::Level(index), &levels, &mut motion, &mut mission);
            prefs.minimap_size = 3;
        }
        if matches!(smoke.stage, 2 | 7) {
            let (w, h) = if smoke.stage == 2 { (84, 60) } else { (60, 84) };
            levels.0 = vec![fixture(w, h, 1024)];
            game.enter(Mode::Level(0), &levels, &mut motion, &mut mission);
            dense(&mut motion, levels.0[0].bounds);
        }
        if smoke.stage == 6 {
            window.resolution.set(440.0, 320.0);
        }
        if smoke.stage == 8 {
            window.resolution.set(960.0, 640.0);
            levels.0 = vec![fixture(5, 1, 1), fixture(5, 1, 1)];
            game.enter(Mode::Level(0), &levels, &mut motion, &mut mission);
            smoke.revision = game.revision;
        }
    }
    match smoke.stage {
        39 | 42 | 45 | 48 if smoke.elapsed >= 1.5 => keys.press(KeyCode::Escape),
        40 | 43 | 46 | 49 => keys.press(KeyCode::Escape),
        33 if smoke.elapsed >= 1.5 => {
            keys.press(KeyCode::Minus);
        }
        34 => {
            keys.press(KeyCode::Minus);
        }
        35 if smoke.frame == 2 => tap(&mut keys, KeyCode::Tab),
        36 if smoke.frame == 2 => tap(&mut keys, KeyCode::Equal),
        0 | 13 if smoke.frame > 4 => {
            keys.press(KeyCode::Equal);
            if map.active {
                smoke.captured = true;
            }
        }
        20 | 27 if smoke.frame > 4 => {
            keys.press(KeyCode::Equal);
        }
        21 if smoke.frame == 2 => tap(&mut keys, KeyCode::Tab),
        22 | 31 if smoke.frame > 4 => {
            keys.press(KeyCode::Escape);
        }
        25 | 28 if smoke.elapsed >= 1.5 => {
            keys.press(KeyCode::Backspace);
        }
        26 | 29 => {
            keys.press(KeyCode::Backspace);
        }
        30 if smoke.elapsed >= 1.5 => {
            keys.press(KeyCode::Escape);
        }
        15 if smoke.frame == 2 => tap(&mut keys, KeyCode::Tab),
        16 if (2..200).contains(&smoke.frame) => tap(&mut keys, KeyCode::ArrowRight),
        17 if smoke.frame == 2 => tap(&mut keys, KeyCode::Backslash),
        17 if smoke.frame == 4 => tap(&mut keys, KeyCode::KeyF),
        17 if smoke.frame == 6 => tap(&mut keys, KeyCode::KeyL),
        18 if smoke.frame == 2 => tap(&mut keys, KeyCode::Backslash),
        3 if smoke.frame == 2 && map.framing != crate::map_view::Framing::Follow => {
            tap(&mut keys, KeyCode::Backslash)
        }
        4 if (2..35).contains(&smoke.frame) => tap(&mut keys, KeyCode::ArrowRight),
        5 if matches!(smoke.frame, 2 | 4) => tap(&mut keys, KeyCode::Backslash),
        8 if smoke.frame == 3 => tap(&mut keys, KeyCode::KeyL),
        8 if game.revision != smoke.revision => {
            assert!(map.active);
            smoke.captured = true;
        }
        9 | 10 => {
            if game.transitioning() && game.notice.starts_with("Complete") {
                assert_eq!(motion.moves(), 1);
            }
            let key = match smoke.frame {
                3 => Some(KeyCode::KeyG),
                5 => Some(KeyCode::KeyS),
                7 => Some(KeyCode::KeyL),
                12 => Some(KeyCode::KeyL),
                17 => Some(KeyCode::KeyG),
                _ => None,
            };
            if let Some(key) = key {
                tap(&mut keys, key);
            }
            if smoke.frame > 17
                && (smoke.stage == 9 && game.mode == Mode::Level(1)
                    || smoke.stage == 10 && game.mode == Mode::Hub)
            {
                if smoke.stage == 9 {
                    assert!(map.active);
                } else {
                    assert!(!map.active);
                }
                smoke.captured = true;
            }
        }
        11 if smoke.frame == 2 => {
            prefs.controls_hidden = true;
        }
        _ => {}
    }
    if matches!(smoke.stage, 0 | 13 | 20 | 27)
        && !map.active
        && keys.pressed(KeyCode::Equal)
        && actual_keys.pressed(KeyCode::Equal)
        && !map.entry_hint().contains('%')
    {
        keys.release(KeyCode::Equal);
        info!(
            "Palette/fullmap smoke rearming canceled map-entry hold at stage {} with a fresh edge",
            smoke.stage
        );
    }
    if matches!(smoke.stage, 33 | 34)
        && prefs.minimap_size != crate::minimap::HIDDEN_SIZE
        && keys.pressed(KeyCode::Minus)
        && actual_keys.pressed(KeyCode::Minus)
        && !map.normal_hint(prefs.minimap_size).contains('%')
    {
        keys.release(KeyCode::Minus);
        info!(
            "Minimap smoke rearming canceled hide hold at stage {} with a fresh edge",
            smoke.stage
        );
    }
    // Host stalls/focus changes intentionally cancel production holds. The
    // injected runner must release and send a new edge, not assume that a held
    // key eventually acts after cancellation. Never rearm a completed clear.
    let held_action = match smoke.stage {
        22 | 30 | 31 | 39 | 40 | 42 | 43 | 45 | 46 | 48 | 49 => {
            Some((crate::game::HeldAction::Hub, KeyCode::Escape))
        }
        25 | 26 | 28 | 29 => Some((crate::game::HeldAction::Clear, KeyCode::Backspace)),
        _ => None,
    };
    if let Some((action, key)) = held_action {
        let unfinished = match action {
            crate::game::HeldAction::Hub => game.mode.holds_to_hub(),
            crate::game::HeldAction::Clear => {
                game.mode == Mode::Palette
                    && !motion.ink.segments([0, 0], [-8, 8, -8, 8]).is_empty()
            }
        };
        if unfinished
            && keys.pressed(key)
            && actual_keys.pressed(key)
            && !game.action_hint(action).contains('%')
        {
            keys.release(key);
            info!(
                "Palette smoke rearming canceled {action:?} hold at stage {} with a fresh edge",
                smoke.stage
            );
        }
    }
    if smoke.stage == 2 && (10..230).contains(&smoke.frame) {
        let bounds = levels.0[0].bounds;
        let n = smoke.frame as i64 - 10;
        motion
            .ink
            .record(offset(bounds[0], [n % 83, n / 83]), [1, 0]);
    }
    if smoke.stage == 6 && smoke.frame == 20 {
        keys.press(KeyCode::Tab);
    }
    let released = actual_keys
        .get_pressed()
        .copied()
        .filter(|key| !keys.pressed(*key))
        .collect::<Vec<_>>();
    for key in released {
        actual_keys.release(key);
    }
    for key in keys.get_pressed() {
        actual_keys.press(*key);
    }
    // Exclude generated-fixture construction / resize settlement and readback waits.
    if map.active && smoke.frame > 10 && !smoke.pending {
        smoke.frames.push(time.delta_secs_f64() * 1000.0);
        smoke.stage_frames.push(time.delta_secs_f64() * 1000.0);
    }
    smoke.elapsed += time.delta_secs();
    smoke.frame += 1;
}
#[allow(clippy::too_many_arguments)]
pub fn capture(
    mut commands: Commands,
    mut smoke: ResMut<Smoke>,
    map: Res<MapState>,
    layers: Res<super::Layers>,
    game: Res<Game>,
    motion: Res<Motion>,
    prefs: Res<Preferences>,
    text_rows: Query<(&Text2d, &Transform, &Visibility)>,
) {
    if smoke.directory.is_some() && matches!(smoke.stage, 5 | 18) {
        let freeze_frame = if smoke.stage == 5 { 5 } else { 3 };
        if smoke.frame == freeze_frame {
            assert_eq!(map.framing, crate::map_view::Framing::Inspect);
            smoke.frozen_projection = layers.terrain_key.map(|(_, p)| p);
        } else if smoke.frame > freeze_frame && !smoke.pending {
            assert!(
                layers.terrain_key.map(|(_, p)| p) == smoke.frozen_projection,
                "unfollow changed frozen center/zoom"
            );
        }
    }
    let awaiting_action = (smoke.stage == 33 && !map.normal_hint(prefs.minimap_size).contains('%'))
        || (smoke.stage == 34 && prefs.minimap_size != crate::minimap::HIDDEN_SIZE)
        || (matches!(smoke.stage, 20 | 27) && !map.active)
        || (matches!(smoke.stage, 22 | 31) && game.mode != Mode::Hub)
        || (matches!(smoke.stage, 26 | 29)
            && !motion.ink.segments([0, 0], [-8, 8, -8, 8]).is_empty())
        || (matches!(smoke.stage, 25 | 28)
            && !game
                .action_hint(crate::game::HeldAction::Clear)
                .contains('%'))
        || (matches!(smoke.stage, 30 | 39 | 42 | 45 | 48)
            && !game.action_hint(crate::game::HeldAction::Hub).contains('%'))
        || (matches!(smoke.stage, 40 | 43 | 46 | 49) && game.mode != Mode::Hub);
    if smoke.directory.is_none()
        || awaiting_action
        || smoke.pending
        || matches!(smoke.stage, 0 | 8 | 9 | 10 | 13)
        || smoke.frame
            < if smoke.stage == 2 {
                235
            } else if smoke.stage == 16 {
                220
            } else {
                75
            }
        || smoke.elapsed < 2.0
    {
        return;
    }
    if (19..=23).contains(&smoke.stage) {
        assert_eq!(
            game.mode,
            if smoke.stage == 22 {
                Mode::Hub
            } else {
                Mode::Palette
            }
        );
        assert_eq!(map.active, matches!(smoke.stage, 20 | 21));
        assert_eq!(motion.exact_position(), Position::whole([0, 0]));
        if smoke.stage <= 21 {
            assert_eq!(motion.moves(), 1);
            assert!(motion.ink.revision() > 0);
        } else {
            assert_eq!(motion.moves(), 0);
            assert_eq!(motion.ink.revision(), 0);
            assert!(!motion.recording() && !motion.replaying());
        }
    }
    if (24..=31).contains(&smoke.stage) {
        assert_eq!(
            game.mode,
            if smoke.stage == 31 {
                Mode::Hub
            } else {
                Mode::Palette
            }
        );
        assert_eq!(map.active, (27..=29).contains(&smoke.stage));
        assert_eq!(motion.exact_position(), Position::whole([0, 0]));
        assert_eq!(
            motion.moves(),
            if smoke.stage == 31 {
                0
            } else if smoke.stage >= 27 {
                2
            } else {
                1
            }
        );
        if matches!(smoke.stage, 26 | 29 | 30) {
            assert_eq!(
                game.revision, smoke.revision,
                "clear must not reset the scene/view"
            );
            assert!(motion.ink.segments([0, 0], [-8, 8, -8, 8]).is_empty());
            assert!(!motion.recording() && !motion.replaying() && !motion.moving());
        } else if smoke.stage < 31 {
            assert!(!motion.ink.segments([0, 0], [-8, 8, -8, 8]).is_empty());
        }
        if matches!(smoke.stage, 25 | 28 | 30) {
            let action = if smoke.stage == 30 {
                crate::game::HeldAction::Hub
            } else {
                crate::game::HeldAction::Clear
            };
            assert!(
                game.action_hint(action).contains('%'),
                "hold-progress capture was not armed"
            );
        }
    }
    if smoke.minimap_only {
        let snapshot = (
            motion.exact_position(),
            motion.ink.revision(),
            motion.moves(),
            game.revision,
        );
        if smoke.stage == 32 {
            smoke.visibility_snapshot = Some(snapshot);
        }
        assert_eq!(
            Some(snapshot),
            smoke.visibility_snapshot,
            "visibility controls changed gameplay or ink"
        );
        assert_eq!(game.mode, Mode::Palette);
        assert!(!map.active);
        assert_eq!(
            prefs.minimap_size,
            if matches!(smoke.stage, 34 | 35) {
                crate::minimap::HIDDEN_SIZE
            } else {
                -1
            }
        );
        assert_eq!(prefs.controls_hidden, matches!(smoke.stage, 35 | 36));
    }
    if smoke.level_return_only {
        let hub = matches!(smoke.stage, 40 | 43 | 46 | 49);
        let expected = if hub {
            Mode::Hub
        } else if smoke.stage >= 44 {
            Mode::Palette
        } else {
            Mode::Level(0)
        };
        assert_eq!(game.mode, expected);
        assert_eq!(map.active, matches!(smoke.stage, 41 | 47));
        assert_eq!(motion.exact_position(), Position::whole([0, 0]));
        assert_eq!(motion.moves(), u64::from(!hub));
        assert!(!motion.recording() && !motion.replaying() && !motion.moving());
        if hub {
            assert_eq!(
                motion.ink.segments([0, 0], [-9, 9, -9, 9]),
                vec![(Vec2::ZERO, Vec2::ZERO)]
            );
        }
        if matches!(smoke.stage, 39 | 42 | 45 | 48) {
            assert!(game.action_hint(crate::game::HeldAction::Hub).contains('%'));
            let indicators = text_rows
                .iter()
                .filter(|(text, transform, visibility)| {
                    **visibility != Visibility::Hidden
                        && transform.scale.x > 0.0
                        && text.0.starts_with("esc /")
                        && text.0.contains('%')
                })
                .count();
            assert_eq!(indicators, 1, "Esc progress has exactly one visible owner");
        }
    }
    let directory = smoke.directory.as_ref().unwrap();
    let path = directory.join(if smoke.level_return_only {
        format!("{:02}-level-return.png", smoke.stage)
    } else if smoke.minimap_only {
        format!("{:02}-minimap.png", smoke.stage)
    } else if smoke.stage >= 19 {
        format!("{:02}-palette.png", smoke.stage)
    } else if matches!(smoke.stage, 5 | 18) {
        format!("{:02}-unfollow-freeze.png", smoke.stage)
    } else {
        format!("{:02}-fullmap.png", smoke.stage)
    });
    let mut cpu = layers
        .samples
        .iter()
        .rev()
        .take(60)
        .copied()
        .collect::<Vec<_>>();
    cpu.sort_by(f64::total_cmp);
    let q = |p: f64| {
        if cpu.is_empty() {
            f64::NAN // No fullmap CPU samples in a focused normal-view stage.
        } else {
            cpu[((cpu.len() as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(cpu.len() - 1)]
        }
    };
    let report = format!(
        "stage {}: mode {:?} map={} frame={:?} endpoint={:?} moves={} hidden={} terrain_rebuilds={} ink_rebuilds={} map_cpu_recent_p95={:.3}ms p99={:.3}ms max={:.3}ms",
        smoke.stage,
        game.mode,
        map.active,
        map.framing,
        motion.exact_position(),
        motion.moves(),
        prefs.controls_hidden,
        layers.terrain_rebuilds,
        layers.ink_rebuilds,
        q(0.95),
        q(0.99),
        q(1.0)
    );
    info!("{report}");
    smoke.reports.push(report);
    if matches!(smoke.stage, 14 | 20) {
        smoke.tab_projection = layers.terrain_key.map(|(_, p)| p);
    }
    if matches!(smoke.stage, 15 | 21) {
        assert!(
            layers.terrain_key.map(|(_, p)| p) == smoke.tab_projection,
            "Tab changed unbounded-map projection"
        );
    }
    // Probe inside the live body, away from the eyes/grin, after normal-view
    // clear. Art delegates the circle to the ink renderer: erasing history must
    // not leave a floating face even when the marker-only minimap looks correct.
    let body_probe = (smoke.stage == 26).then(|| {
        let pose = motion.pose(prefs.motion.reduced());
        pose.ground + Vec2::new(-20.0, 15.0) - pose.camera
    });
    smoke.pending = true;
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(path))
        .observe(
            move |event: On<ScreenshotCaptured>, mut smoke: ResMut<Smoke>| {
                let data = event.image.data.as_ref().expect("readback data");
                if !data.iter().any(|v| *v != 0) {
                    std::fs::write(
                    smoke
                        .directory
                        .as_ref()
                        .unwrap()
                        .join("FAILED-readback.txt"),
                    format!(
                        "Blank GPU readback: stage {}. No rendering/performance acceptance.\n{}",
                        smoke.stage,
                        smoke.reports.join("\n")
                    ),
                )
                .unwrap();
                }
                assert!(data.iter().any(|v| *v != 0), "blank fullmap GPU readback");
                let size = event.image.texture_descriptor.size;
                let center = ((size.height as usize / 2) * size.width as usize
                    + size.width as usize / 2)
                    * 4;
                assert_eq!(
                    data[center + 3],
                    255,
                    "blank/incomplete fullmap GPU readback"
                );
                if let Some(point) = body_probe {
                    let scale = event.image.size().as_vec2() / Vec2::new(960.0, 640.0);
                    let pixel = (Vec2::new(point.x + 480.0, 320.0 - point.y) * scale).as_uvec2();
                    let color = event
                        .image
                        .get_color_at(pixel.x, pixel.y)
                        .unwrap()
                        .to_srgba()
                        .to_u8_array();
                    let expected = crate::art::BODY_INK.to_srgba().to_u8_array();
                    assert!(
                        (0..3).all(|i| color[i].abs_diff(expected[i]) <= 3),
                        "clear removed Vimmy's live body: {color:?}"
                    );
                }
                if matches!(smoke.stage, 14 | 20) {
                    smoke.tab_reference = Some(event.image.clone());
                }
                if matches!(smoke.stage, 15 | 21) {
                    let reference = smoke.tab_reference.as_ref().unwrap();
                    let p = smoke.tab_projection.unwrap();
                    let width = size.width as usize;
                    let height = size.height as usize;
                    let scale = width as f32 / 960.0;
                    let left = ((480.0 + p.content.min.x) * scale).ceil() as usize;
                    let right = ((480.0 + p.content.max.x) * scale).floor() as usize;
                    let top = ((320.0 - p.content.max.y) * scale).ceil() as usize;
                    let bottom = ((320.0 - p.content.min.y) * scale).floor() as usize;
                    assert_eq!(
                        reference.texture_descriptor.size,
                        event.image.texture_descriptor.size
                    );
                    for y in top..bottom.min(height) {
                        let range = (y * width + left) * 4..(y * width + right.min(width)) * 4;
                        assert_eq!(
                            &data[range.clone()],
                            &reference.data.as_ref().unwrap()[range],
                            "Tab moved/changed unbounded-map pixels"
                        );
                    }
                }
                smoke.captured = true;
            },
        );
}
