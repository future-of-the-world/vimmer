mod art;
mod buffer;
#[cfg(test)]
mod buffer_tests;
#[cfg(test)]
mod canvas_tests;
#[cfg(not(target_arch = "wasm32"))]
mod cli;
mod command;
mod convert;
#[cfg(test)]
mod covered_render_tests;
#[cfg(feature = "doom")]
mod doom;
mod drawing_image;
#[cfg(test)]
mod fullmap_tests;
mod game;
mod hud;
mod ink;
mod ink_svg;
mod input;
mod level;
#[cfg(test)]
mod level_return_tests;
mod level_smoke;
mod map_view;
mod minimap;
#[cfg(test)]
mod minimap_visibility_tests;
mod mission;
mod mobile_grid;
#[cfg(any(target_os = "macos", target_arch = "wasm32"))]
mod modifier_input;
mod motion;
mod profile;
mod scene;
mod sound;
#[cfg(test)]
mod typed_diagonal_tests;
#[cfg(any(target_arch = "wasm32", test))]
mod web_input;
#[cfg(target_arch = "wasm32")]
mod web_pacing;
#[cfg(any(target_arch = "wasm32", test))]
mod web_playback;
#[cfg(target_arch = "wasm32")]
mod web_start;
#[cfg(any(target_arch = "wasm32", test))]
mod web_view;
mod world;

use bevy::{
    app::AppExit,
    audio::{AudioSink, AudioSinkPlayback, Volume},
    prelude::*,
    render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    sprite::Anchor,
    text::{Font, FontSize},
    window::{PresentMode, PrimaryWindow, WindowResizeConstraints},
    winit::WinitSettings,
};
use command::CommandInput;
use game::{Game, Mode};
use input::DirectionChords;
use level::Levels;
use mission::Mission;
use motion::{CELL, Direction, MAX_COUNTER, Motion, MotionMode};
#[cfg(test)]
use std::time::Duration;
use std::{collections::VecDeque, path::PathBuf};
#[cfg(test)]
use world::Terrain;
use world::{Cell, DEFAULT_SEED};

const MINUS_HALF_LABEL: &str = "−S";
const INK: Color = Color::srgb_u8(0x42, 0x49, 0x40);
const KEY_CODES: [KeyCode; 4] = [KeyCode::KeyH, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL];
const SPEED_KEYS: [(KeyCode, u32); 3] =
    [(KeyCode::KeyA, 1), (KeyCode::KeyS, 3), (KeyCode::KeyD, 5)];

#[derive(Component)]
enum SceneNode {
    Body,
    Face,
    Eye,
    Coordinates,
    Counter,
    HoldLabel,
    CycleLabel,
    EndCycleLabel,
    MinusHalfKey,
    MinusHalfKeyLabel,
    MinusHalfLabel,
    ControlsLabel,
    HubReturnLabel,
    ClearInkLabel,
    PenLabel,
    LinkLabel,
    NavigationLabel,
    #[cfg(any(test, target_arch = "wasm32"))]
    ExportLabel,
    #[cfg(any(test, target_arch = "wasm32"))]
    TextLabel,
    SpeedKey(usize),
    SpeedKeyLabel(usize),
    SpeedAmount(usize),
    Key(Direction),
    KeyLabel(Direction),
    Arrow(Direction),
    SoundLabel,
}

#[derive(SystemSet, Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum CanvasSystems {
    Clipboard,
    Play,
}

#[derive(Resource, Default)]
struct Preferences {
    muted: bool,
    // Non-default animation is used only by native smoke fixtures and tests.
    motion: MotionMode,
    minimap_size: i8,
    controls_hidden: bool,
    mobile_viewer: bool,
    #[cfg(feature = "canvas-grid-trial")]
    compact_canvas_grid: bool,
    #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
    compact_settled_payload: bool,
}

#[derive(Resource, Default)]
struct Pointer {
    captured: Option<Direction>,
}

#[derive(Resource, Default)]
struct Arrival(bool);

#[derive(Resource)]
struct SoundBank {
    clips: Vec<Handle<AudioSource>>,
    next: usize,
    since_last: f32,
}

#[derive(Resource)]
struct KeycapMaterials {
    normal: Handle<ColorMaterial>,
    pressed: Handle<ColorMaterial>,
}

impl KeycapMaterials {
    fn select(&self, material: Option<Mut<MeshMaterial2d<ColorMaterial>>>, held: bool) {
        let handle = if held { &self.pressed } else { &self.normal };
        if let Some(mut material) = material
            && material.0 != *handle
        {
            material.0 = handle.clone();
        }
    }
}

#[derive(Component)]
enum GridPlane {
    Mesh,
    Quad,
}

#[derive(Resource)]
struct Grid {
    mesh: Handle<Mesh>,
    bounds: Option<[i32; 4]>,
    quad: Option<Handle<mobile_grid::GridMaterial>>,
}

fn wide_canvas(scale: f32, mobile: bool) -> bool {
    // Desktop mesh tessellation stalls at 16, 9 and 4 px per cell.
    scale >= if mobile { 20.0 } else { CELL / 16.0 }
}

fn grid_frame(center: Vec2, size: Vec2, scale: f32, recycle: bool) -> ([i32; 4], Vec2) {
    let half = size * (0.5 * scale) + Vec2::splat(CELL);
    let (center, half, anchor) = if recycle {
        // A whole-cell translation preserves grid phase. Half a cell of extra
        // coverage keeps the view inside the same mesh between anchor changes.
        (
            Vec2::ZERO,
            half + Vec2::splat(CELL * 0.5),
            (center / CELL).round() * CELL,
        )
    } else {
        (center, half, Vec2::ZERO)
    };
    let min = (center - half - art::GRID_OFFSET) / CELL;
    let max = (center + half - art::GRID_OFFSET) / CELL;
    (
        [
            min.x.floor() as i32,
            max.x.ceil() as i32,
            min.y.floor() as i32,
            max.y.ceil() as i32,
        ],
        anchor,
    )
}

#[derive(Component)]
struct Voice {
    age: f32,
    fade: Option<f32>,
}

impl Voice {
    #[cfg(any(target_arch = "wasm32", test))]
    fn tail_wait(&self, has_sink: bool) -> Option<f32> {
        // Once the generated clip should be over, poll for backend completion
        // normally (including the existing missing-device/stuck-voice timeout).
        (has_sink && self.fade.is_none() && self.age < sound::DURATION)
            .then_some(sound::DURATION - self.age)
    }
}

#[derive(Resource, Default)]
struct Capture {
    smoke: bool,
    levels: bool,
    levels_seen: usize,
    route_revision: u64,
    route_cursor: Cell,
    level_batch_sent: bool,
    level_preview: Option<usize>,
    level_retry: u8,
    level_retry_captured: bool,
    cycle_stage: u8,
    cycle_playback_captured: bool,
    path: Option<PathBuf>,
    frame: u32,
    captured: bool,
    requested: bool,
    near_target_requested: bool,
    route: VecDeque<Cell>,
    route_target: Option<Cell>,
    settled_frames: u32,
    smoke_moves: u64,
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    match cli::dispatch().and_then(|handled| if handled { Ok(()) } else { run() }) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            cli::report(error.as_ref());
            std::process::ExitCode::FAILURE
        }
    }
}

// Minted drawings store geometry rather than a pen path. Use the same checked
// reconstruction as `vimmer convert art.vma art.vms` before scheduling lesson playback.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn gallery_script(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > vimmer_script::BROWSER_VMA_BYTES {
        return Err("Drawing exceeds the Canvas byte limit".into());
    }
    vimmer_script::decode_vma(bytes, vimmer_script::BROWSER_VMA_STROKES).map_err(str::to_owned)?;
    motion::vma::decompile(bytes).map_err(str::to_owned)
}

// Load/instantiate the large Wasm module asynchronously before starting Bevy.
// Keep the browser entry separate from module initialization.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start(
    script: Option<String>,
    _doom_url: Option<String>,
    read_only: bool,
) -> Result<(), wasm_bindgen::JsValue> {
    #[cfg(feature = "doom")]
    doom::set_web_url(_doom_url);
    web_view::enable(read_only);
    let startup = script.and_then(web_start::StartupScript::new);
    run(startup, read_only).map_err(|error| wasm_bindgen::JsValue::from_str(&error.to_string()))
}

fn run(
    #[cfg(target_arch = "wasm32")] startup: Option<web_start::StartupScript>,
    #[cfg(target_arch = "wasm32")] read_only: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "perf")]
    profile::reset();
    let mut prefs = Preferences::default();
    #[cfg(target_arch = "wasm32")]
    if read_only {
        prefs.mobile_viewer = true;
        prefs.controls_hidden = true;
        prefs.muted = true;
    }
    let mut capture = Capture::default();
    let mut hud_smoke = hud::smoke::Smoke::default();
    let mut ink_smoke = ink::smoke::Smoke::default();
    let mut fullmap_smoke = minimap::fullmap::smoke::Smoke::default();
    let mut seed = DEFAULT_SEED;
    #[cfg(not(target_arch = "wasm32"))]
    let mut args = std::env::args().skip(1);
    // std::env::args is unsupported in browsers. Native capture/CLI options stay native.
    #[cfg(target_arch = "wasm32")]
    let mut args = std::iter::empty::<String>();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            #[cfg(feature = "canvas-grid-trial")]
            "--perf-compact-canvas-grid" => prefs.compact_canvas_grid = true,
            #[cfg(all(feature = "settled-payload-trial", not(target_arch = "wasm32")))]
            "--perf-compact-settled-payload" => prefs.compact_settled_payload = true,
            "--mute" => prefs.muted = true,
            "--smoke-test" => capture.smoke = true,
            "--smoke-fullmap" => {
                fullmap_smoke.directory = Some(
                    args.next()
                        .ok_or("--smoke-fullmap needs a directory")?
                        .into(),
                );
            }
            "--smoke-canvas" => {
                fullmap_smoke = minimap::fullmap::smoke::Smoke::canvas(
                    args.next()
                        .ok_or("--smoke-canvas needs a directory")?
                        .into(),
                );
            }
            "--smoke-minimap" => {
                fullmap_smoke = minimap::fullmap::smoke::Smoke::minimap_visibility(
                    args.next()
                        .ok_or("--smoke-minimap needs a directory")?
                        .into(),
                );
            }
            "--smoke-level-return" => {
                fullmap_smoke = minimap::fullmap::smoke::Smoke::level_return(
                    args.next()
                        .ok_or("--smoke-level-return needs a directory")?
                        .into(),
                );
            }
            "--smoke-ink" | "--smoke-ink-offscreen" => {
                ink_smoke.offscreen = arg == "--smoke-ink-offscreen";
                ink_smoke.directory =
                    Some(args.next().ok_or("--smoke-ink needs a directory")?.into());
            }
            "--smoke-hud" => {
                hud_smoke.directory =
                    Some(args.next().ok_or("--smoke-hud needs a directory")?.into());
            }
            "--smoke-levels" => {
                capture.smoke = true;
                capture.levels = true;
            }
            "--seed" => {
                seed = args
                    .next()
                    .ok_or("--seed needs an unsigned integer")?
                    .parse()
                    .map_err(|_| "--seed needs an unsigned integer. Example: vimmer --seed 42")?
            }
            "--screenshot" => {
                capture.path = Some(args.next().ok_or("--screenshot needs a PNG path")?.into())
            }
            #[cfg(not(target_arch = "wasm32"))]
            "--help" | "-h" => {
                cli::print_index();
                return Ok(());
            }
            _ => {
                return Err(
                    format!("Unknown option: {arg}\n\nTry `vimmer --help` for usage.").into(),
                );
            }
        }
    }
    if let Some(directory) = &fullmap_smoke.directory {
        if capture.smoke
            || capture.path.is_some()
            || hud_smoke.directory.is_some()
            || ink_smoke.directory.is_some()
        {
            return Err("fullmap smoke cannot combine with other capture modes".into());
        }
        std::fs::create_dir_all(directory)?;
    }
    for (directory, other) in [
        (&hud_smoke.directory, &ink_smoke.directory),
        (&ink_smoke.directory, &hud_smoke.directory),
    ] {
        if let Some(directory) = directory {
            if capture.smoke || capture.path.is_some() || other.is_some() {
                return Err("HUD/ink smoke cannot be combined with other capture modes".into());
            }
            std::fs::create_dir_all(directory)?;
        }
    }
    if capture.smoke && capture.path.is_none() {
        capture.path = Some(
            if capture.levels {
                "screenshots/levels-smoke.png"
            } else {
                "screenshots/smoke.png"
            }
            .into(),
        );
    }
    if let Some(path) = &capture.path
        && let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let testing_render = capture.smoke
        || hud_smoke.directory.is_some()
        || ink_smoke.directory.is_some()
        || fullmap_smoke.directory.is_some();
    let levels = Levels::shipped()?;
    let mut game = if testing_render {
        Game::new(seed)
    } else {
        Game::canvas_only(seed)
    };
    let mut motion = Motion::default();
    let mut mission = Mission::fixed(game::JOURNEY_PORTAL);
    game.enter(
        if capture.smoke && !capture.levels {
            Mode::Journey
        } else {
            game.mode
        },
        &levels,
        &mut motion,
        &mut mission,
    );
    let mut app = App::new();
    app.insert_resource(prefs)
        .insert_resource(capture)
        .insert_resource(hud_smoke)
        .insert_resource(ink_smoke)
        .insert_resource(fullmap_smoke)
        .insert_resource(motion)
        .insert_resource(mission)
        .insert_resource(levels)
        .insert_resource(game)
        .init_resource::<Pointer>()
        .init_resource::<map_view::MapState>()
        .init_resource::<DirectionChords>()
        .init_resource::<buffer::TextBuffer>()
        .init_resource::<Arrival>()
        .insert_resource(ClearColor(Color::srgb_u8(0xD4, 0xD6, 0xD1)))
        // Keep animating when unfocused, subject to the platform's frame scheduling.
        .insert_resource(WinitSettings::continuous())
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "vimmer — a quiet place between thoughts".into(),
                resolution: (960, 640).into(),
                resize_constraints: WindowResizeConstraints {
                    min_width: 440.0,
                    min_height: 320.0,
                    ..default()
                },
                present_mode: PresentMode::AutoVsync,
                #[cfg(target_arch = "wasm32")]
                canvas: Some("#vimmer".into()),
                #[cfg(target_arch = "wasm32")]
                fit_canvas_to_parent: true,
                #[cfg(target_arch = "wasm32")]
                prevent_default_event_handling: false,
                ..default()
            }),
            ..default()
        }))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (
                hud::smoke::drive,
                ink::smoke::drive,
                minimap::fullmap::smoke::drive,
                scripted_input,
                buffer::input
                    .in_set(CanvasSystems::Clipboard)
                    .run_if(hud::smoke::inactive)
                    .run_if(ink::smoke::inactive),
                (
                    drive
                        .run_if(hud::smoke::inactive)
                        .run_if(ink::smoke::inactive),
                    game::update
                        .run_if(hud::smoke::inactive)
                        .run_if(ink::smoke::inactive),
                    minimap::fullmap::reconcile,
                    audio,
                )
                    .chain()
                    .in_set(CanvasSystems::Play),
                // A modal drawing can suspend gameplay without suspending the sheet it is drawn on.
                paint,
                scene::paint,
                ink::paint,
                minimap::paint,
                minimap::fullmap::paint,
                scene::world_visibility,
                hud::smoke::capture,
                ink::smoke::capture,
                minimap::fullmap::smoke::capture,
                capture_screen,
            )
                .chain(),
        )
        .add_plugins(hud::plugin)
        .add_systems(PostUpdate, hud::smoke::measure.after(hud::apply_visibility));
    input::install_typed_directions(&mut app);
    app.add_plugins(mobile_grid::plugin);
    #[cfg(feature = "doom")]
    app.add_plugins(doom::plugin);
    #[cfg(any(target_os = "macos", target_arch = "wasm32"))]
    app.add_plugins(modifier_input::plugin);
    #[cfg(feature = "perf")]
    app.add_systems(First, profile::begin_frame)
        .add_systems(Last, (profile::view, profile::end_frame).chain());
    #[cfg(target_arch = "wasm32")]
    app.add_systems(Startup, web_pacing::install_wake)
        .add_systems(Last, web_pacing::schedule)
        .add_systems(First, web_playback::tick)
        .add_systems(
            Update,
            ink::export::browser::snapshot.before(CanvasSystems::Play),
        )
        .add_systems(
            Update,
            web_playback::arm
                .after(game::update)
                .in_set(CanvasSystems::Play),
        );
    #[cfg(target_arch = "wasm32")]
    web_start::install(&mut app, startup);
    let exit = app.run();
    #[cfg(all(feature = "perf", not(target_arch = "wasm32")))]
    eprintln!("vimmer-perf {}", profile::snapshot());
    match exit {
        AppExit::Success => Ok(()),
        other => Err(format!("Bevy exited with {other:?}").into()),
    }
}

#[cfg(all(feature = "perf", target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_snapshot() -> String {
    profile::snapshot()
}

#[cfg(all(feature = "perf", target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_reset() {
    profile::reset();
}

#[cfg(all(feature = "perf", target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_set_anchor_overlap(enabled: bool) {
    profile::set_anchor_overlap(enabled);
}

fn setup(
    mut commands: Commands,
    (mut meshes, mut materials): (ResMut<Assets<Mesh>>, ResMut<Assets<ColorMaterial>>),
    grid_materials: Option<ResMut<Assets<mobile_grid::GridMaterial>>>,
    (mut sources, mut fonts): (ResMut<Assets<AudioSource>>, ResMut<Assets<Font>>),
    mut images: Option<ResMut<Assets<Image>>>,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    smoke: Option<Res<ink::smoke::Smoke>>,
) {
    let mut camera = commands.spawn((Camera2d, Msaa::Sample4));
    if smoke.as_ref().is_some_and(|s| s.offscreen) {
        // Separate GPU-composition evidence, never a substitute window pass.
        // Image targets explicitly carry the real window's backing scale, so
        // Bevy keeps the same logical camera area without projection overrides.
        let window = window.expect("offscreen fixture primary window");
        let mut image = Image::new_target_texture(
            window.physical_width(),
            window.physical_height(),
            bevy::render::render_resource::TextureFormat::Bgra8UnormSrgb,
            None,
        );
        image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
        let handle = images
            .as_mut()
            .expect("offscreen fixture image assets")
            .add(image);
        camera.insert(bevy::camera::RenderTarget::Image(
            bevy::camera::ImageRenderTarget {
                handle,
                scale_factor: window.scale_factor(),
            },
        ));
        info!(
            "ink offscreen fixture: logical={}x{} backing={}x{} scale={} MSAA=4",
            window.width(),
            window.height(),
            window.physical_width(),
            window.physical_height(),
            window.scale_factor()
        );
    }
    scene::spawn(&mut commands, &mut meshes, &mut materials);
    hud::spawn(&mut commands, &mut meshes, &mut materials);
    minimap::fullmap::spawn(&mut commands, &mut meshes, &mut materials);
    minimap::spawn(&mut commands, &mut meshes, &mut materials);
    art::spawn(&mut commands, &mut meshes, &mut materials);
    ink::spawn(&mut commands, &mut meshes, &mut materials);
    commands.insert_resource(SoundBank {
        clips: (0..3)
            .map(|i| {
                sources.add(AudioSource {
                    bytes: sound::felt_wav(i).into(),
                })
            })
            .collect(),
        next: 0,
        since_last: 1.0,
    });
    spawn_text(
        &mut commands,
        SceneNode::Coordinates,
        &coordinates([0, 0]),
        scene::HEADER_FONT_SIZE,
        Anchor::CENTER_LEFT,
    );
    spawn_text(&mut commands, SceneNode::Counter, "", 12.0, Anchor::CENTER);
    spawn_text(
        &mut commands,
        SceneNode::HoldLabel,
        "g / cycle",
        12.0,
        Anchor::CENTER_LEFT,
    );
    spawn_text(
        &mut commands,
        SceneNode::CycleLabel,
        "",
        12.0,
        Anchor::CENTER_LEFT,
    );
    spawn_text(
        &mut commands,
        SceneNode::EndCycleLabel,
        "",
        12.0,
        Anchor::CENTER_LEFT,
    );
    spawn_text(
        &mut commands,
        SceneNode::ControlsLabel,
        "tab / hide controls",
        12.0,
        Anchor::CENTER_LEFT,
    );
    for node in [SceneNode::HubReturnLabel, SceneNode::ClearInkLabel] {
        spawn_text(&mut commands, node, "", 12.0, Anchor::CENTER_LEFT);
    }
    for (node, label) in [
        (SceneNode::PenLabel, "' / ink"),
        (SceneNode::LinkLabel, "; / link"),
    ] {
        spawn_text(&mut commands, node, label, 12.0, Anchor::CENTER_LEFT);
    }
    #[cfg(any(test, target_arch = "wasm32"))]
    for (node, label) in [
        (SceneNode::ExportLabel, "e / export"),
        (SceneNode::TextLabel, "t / text"),
    ] {
        spawn_text(&mut commands, node, label, 12.0, Anchor::CENTER_LEFT);
    }
    spawn_text(
        &mut commands,
        SceneNode::SoundLabel,
        "",
        12.0,
        Anchor::CENTER_LEFT,
    );
    let grid_layer = scene::world_layer(&mut commands);
    let grid_mesh = meshes.add(art::grid_mesh([0, 1, 0, 1]));
    commands.spawn((
        GridPlane::Mesh,
        ChildOf(grid_layer),
        Mesh2d(grid_mesh.clone()),
        MeshMaterial2d(materials.add(art::GRID_COLOR)),
        Transform::default(),
    ));
    let quad = grid_materials.and_then(|mut materials| {
        mobile_grid::spawn(&mut commands, &mut meshes, &mut materials, grid_layer)
    });
    commands.insert_resource(Grid {
        mesh: grid_mesh,
        bounds: None,
        quad,
    });
    let key_mesh = meshes.add(art::key_mesh());
    let arrow_mesh = meshes.add(art::arrow_mesh());
    let arrow_material = materials.add(INK);
    let toolbar = spawn_text(
        &mut commands,
        SceneNode::NavigationLabel,
        "",
        scene::HEADER_FONT_SIZE,
        Anchor::CENTER,
    );
    // The 41-cell label reserves eight cells before "pan" for the drawn arrows.
    let cell = scene::HEADER_FONT_SIZE * 0.6;
    for direction in Direction::ALL {
        let delta = direction.delta();
        commands.spawn((
            ChildOf(toolbar),
            Mesh2d(arrow_mesh.clone()),
            MeshMaterial2d(arrow_material.clone()),
            Transform::from_xyz(-4.0 * cell + direction.index() as f32 * 13.0, 0.0, 0.1)
                .with_rotation(Quat::from_rotation_z(delta.y.atan2(delta.x))),
        ));
    }
    let divider = meshes.add(Rectangle::new(1.0, 11.0));
    let muted_ink = materials.add(INK.with_alpha(0.28));
    for offset in [-6.0, 8.0] {
        commands.spawn((
            ChildOf(toolbar),
            Mesh2d(divider.clone()),
            MeshMaterial2d(muted_ink.clone()),
            Transform::from_xyz(offset * cell, 0.0, 0.1),
        ));
    }
    let keycap = materials.add(hud::KEYCAP);
    commands.insert_resource(KeycapMaterials {
        normal: keycap.clone(),
        pressed: materials.add(Color::srgb_u8(0xAE, 0xBB, 0xA3)),
    });
    for (index, (key, amount)) in ["a", "s", "d"]
        .into_iter()
        .zip(SPEED_AMOUNT_LABELS)
        .enumerate()
    {
        commands.spawn((
            SceneNode::SpeedKey(index),
            Mesh2d(key_mesh.clone()),
            MeshMaterial2d(keycap.clone()),
            Transform::default(),
        ));
        spawn_text(
            &mut commands,
            SceneNode::SpeedKeyLabel(index),
            key,
            11.0,
            Anchor::CENTER,
        );
        spawn_text(
            &mut commands,
            SceneNode::SpeedAmount(index),
            amount,
            10.0,
            Anchor::CENTER_LEFT,
        );
    }
    commands.spawn((
        SceneNode::MinusHalfKey,
        Mesh2d(key_mesh.clone()),
        MeshMaterial2d(keycap.clone()),
        Transform::default(),
    ));
    spawn_text(
        &mut commands,
        SceneNode::MinusHalfKeyLabel,
        "f",
        11.0,
        Anchor::CENTER,
    );
    // Use the same Fira Mono Medium face as the charging notes, with the
    // minus glyph omitted from Bevy's default subset restored.
    let minus_half_font = fonts.add(Font::from_bytes(
        include_bytes!("../assets/fonts/FiraMono-Medium.ttf").to_vec(),
    ));
    commands.spawn((
        SceneNode::MinusHalfLabel,
        Text2d::new(MINUS_HALF_LABEL),
        TextFont::from_font_size(10.0).with_font(minus_half_font),
        TextColor(INK),
        Anchor::CENTER_LEFT,
        Transform::default(),
    ));
    for direction in Direction::ALL {
        commands.spawn((
            SceneNode::Key(direction),
            Mesh2d(key_mesh.clone()),
            MeshMaterial2d(keycap.clone()),
            Transform::default(),
        ));
        spawn_text(
            &mut commands,
            SceneNode::KeyLabel(direction),
            ["h", "j", "k", "l"][direction.index()],
            13.0,
            Anchor::CENTER,
        );
        let delta = direction.delta();
        commands.spawn((
            SceneNode::Arrow(direction),
            Mesh2d(arrow_mesh.clone()),
            MeshMaterial2d(arrow_material.clone()),
            Transform::from_rotation(Quat::from_rotation_z(delta.y.atan2(delta.x))),
        ));
    }
}

fn spawn_text(
    commands: &mut Commands,
    node: SceneNode,
    text: &str,
    size: f32,
    anchor: Anchor,
) -> Entity {
    commands
        .spawn((
            node,
            Text2d::new(text),
            TextFont {
                font_size: FontSize::Px(size),
                ..default()
            },
            TextColor(INK),
            anchor,
            Transform::default(),
        ))
        .id()
}

fn coordinates(cell: [i64; 2]) -> String {
    format!("{}:{}", cell[0], cell[1])
}

#[cfg(test)]
fn counter_label(value: u32) -> String {
    value.to_string()
}

const FOOTER_CONTROL_ROW: f32 = 28.0;
const CHARGING_ROW_PADDING: f32 = 13.75;
const SPEED_AMOUNT_LABELS: [&str; SPEED_KEYS.len()] = ["I", "III", "V"];
const SPEED_AMOUNT_OFFSET: f32 = 16.0;
const DIRECTION_ARROW_OFFSET: f32 = 27.0;

fn charging_row_min(size: Vec2) -> Vec2 {
    speed_key_position(0, size) - Vec2::splat(CHARGING_ROW_PADDING * scene::ui_scale(size))
}

fn counter_left(size: Vec2) -> Vec2 {
    Vec2::new(
        charging_row_min(size).x,
        scene::footer_position(size, 0.0, 55.0).y,
    )
}

fn counter_box_size() -> Vec2 {
    // Reserve exactly three digits, matching the real gameplay cap.
    let digits = MAX_COUNTER.ilog10() + 1;
    Vec2::new(digits as f32 * 7.25 + 12.0, 19.5)
}

fn counter_position(size: Vec2) -> Vec2 {
    counter_left(size) + Vec2::X * counter_box_size().x * 0.5 * scene::ui_scale(size)
}

fn speed_key_position(index: usize, size: Vec2) -> Vec2 {
    // Each group reserves the width of its amount at 10px in Fira Mono.
    // The remaining advance (offset, next keycap half-width, and gap) is fixed.
    let advance: f32 = SPEED_AMOUNT_LABELS
        .iter()
        .take(index)
        .map(|label| SPEED_AMOUNT_OFFSET + 12.0 + 20.0 + label.len() as f32 * 6.0)
        .sum();
    scene::footer_position(size, 34.0 + advance, FOOTER_CONTROL_ROW)
}

fn key_position(direction: Direction, size: Vec2) -> Vec2 {
    let (left, spacing, row) = if scene::compact_footer(size) {
        // Pack directions above the charging column, beside the footer rows.
        (34.0, 52.0, 89.0)
    } else {
        (
            size.x / scene::ui_scale(size) * 0.5 - 108.0,
            68.0,
            FOOTER_CONTROL_ROW,
        )
    };
    scene::footer_position(size, left + direction.index() as f32 * spacing, row)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Key(Direction),
    Speed(usize),
    MinusHalf,
    Sound,
    Controls,
}

/// Hit testing uses the same logical-pixel layout as rendering, independent of DPI.
#[cfg(test)]
fn hit_at(cursor: Vec2, size: Vec2) -> Option<Hit> {
    hit_at_layout(cursor, size, &scene::FooterLayout::for_game(size, None))
}

fn hit_at_layout(cursor: Vec2, size: Vec2, footer: &scene::FooterLayout) -> Option<Hit> {
    let p = Vec2::new(cursor.x - size.x * 0.5, size.y * 0.5 - cursor.y);
    let scale = scene::ui_scale(size);
    for d in Direction::ALL {
        if (p - key_position(d, size))
            .abs()
            .cmple(Vec2::splat(16.0 * scale))
            .all()
        {
            return Some(Hit::Key(d));
        }
    }
    for index in 0..SPEED_KEYS.len() {
        if (p - speed_key_position(index, size))
            .abs()
            .cmple(Vec2::splat(12.0 * scale))
            .all()
        {
            return Some(Hit::Speed(index));
        }
    }
    let half_delta = (p - scene::minus_half_position(size)) / scale;
    if (-12.0..44.0).contains(&half_delta.x) && half_delta.y.abs() < 12.0 {
        return Some(Hit::MinusHalf);
    }
    for (position, hit) in [(footer.row(1), Hit::Sound), (footer.row(0), Hit::Controls)] {
        let delta = (p - position) / scale;
        if (0.0..152.0).contains(&delta.x) && delta.y.abs() < 10.0 * footer.text_scale {
            return Some(hit);
        }
    }
    None
}

// Injected ECS parameters are a single input-admission boundary, not unrelated responsibilities.
#[allow(clippy::too_many_arguments)]
fn drive(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut pointer: ResMut<Pointer>,
    mut prefs: ResMut<Preferences>,
    mut motion: ResMut<Motion>,
    mut chords: ResMut<DirectionChords>,
    mut text_buffer: ResMut<buffer::TextBuffer>,
    mut arrival: ResMut<Arrival>,
    capture: Res<Capture>,
    game: Option<Res<Game>>,
    levels: Option<Res<Levels>>,
    mut map: ResMut<map_view::MapState>,
) {
    let size = Vec2::new(window.width(), window.height());
    let input_allowed = !game.as_ref().is_some_and(|game| game.transitioning());
    let focused = capture.smoke || window.focused;
    let keyboard = !input::gameplay_modified(&keys);
    let was_active = map.active;
    let context = minimap::fullmap::context(
        game.as_deref(),
        levels.as_deref(),
        &motion,
        size,
        focused && keyboard && input_allowed,
        web_frame_seconds(&time),
    );
    let map_keys = minimap::fullmap::keys(&keys);
    #[cfg(not(target_arch = "wasm32"))]
    let normal = map.advance(map_keys, context, prefs.minimap_size);
    #[cfg(target_arch = "wasm32")]
    let normal = if prefs.mobile_viewer {
        let input = web_view::take_map_input();
        if input_allowed {
            map.advance_mobile(context.with_mobile_footer(size), input);
        }
        prefs.minimap_size
    } else {
        map.advance_with_inspect(
            map_keys,
            context,
            prefs.minimap_size,
            web_input::take_inspect_intent(),
        )
    };
    let resume_camera = if !prefs.mobile_viewer && !map.active && !was_active && context.allowed {
        let zoom_out = if keys.pressed(KeyCode::KeyI) && keys.pressed(KeyCode::KeyO) {
            0
        } else {
            i8::from(keys.just_pressed(KeyCode::KeyI)) - i8::from(keys.just_pressed(KeyCode::KeyO))
        };
        map.navigate_canvas(
            map_keys,
            context.seconds,
            motion.pose(prefs.motion.reduced()),
            zoom_out,
        )
    } else {
        None
    };
    prefs.minimap_size = normal;
    if map.active || was_active {
        pointer.captured = None;
    }
    let typed_frame = std::mem::take(&mut chords.typed.frame);
    let interrupt = focused
        && keyboard
        && !typed_frame.consumed(KeyCode::KeyC)
        && keys.just_pressed(KeyCode::KeyC);
    if capture.smoke
        || !focused
        || !input_allowed
        || interrupt
        || text_buffer.owns_movement(&motion)
    {
        chords.typed.clear();
    }
    let capturing_directions = chords.typed.capturing();
    if typed_frame.edited {
        // Don't combine a held direction or a half-collected chord with the
        // explicit movement, or let a direction typed in it start repeating.
        pointer.captured = None;
        chords.clear_chord();
    }
    let key_pressed = |key| keyboard && !typed_frame.consumed(key) && keys.just_pressed(key);
    let mut charge = 0;
    let mut minus_half = focused && input_allowed && key_pressed(KeyCode::KeyF);
    let mut presses = Vec::with_capacity(4);
    if !input_allowed {
        text_buffer.clear();
    } else if !focused {
        text_buffer.cancel_clipboard_read();
    }
    if interrupt {
        text_buffer.clear();
    }
    if !focused || capture.smoke {
        pointer.captured = None;
    }
    if focused {
        // Apply charging before movement so a same-update speed + direction chord works.
        for (key, amount) in SPEED_KEYS {
            if key_pressed(key) {
                charge += amount;
            }
        }
        if key_pressed(KeyCode::KeyM) {
            prefs.muted = !prefs.muted;
        }
        if keyboard && input::plain_key(&keys) && keys.just_pressed(KeyCode::Tab) {
            prefs.controls_hidden = !prefs.controls_hidden;
        }
        if prefs.controls_hidden {
            pointer.captured = None;
        }
        // Gather every edge; Motion combines the full button set independently per axis.
        for direction in Direction::ALL {
            if !capturing_directions && key_pressed(KEY_CODES[direction.index()]) {
                presses.push(direction);
            }
        }
        if !capture.smoke
            && !prefs.controls_hidden
            && !map.active
            && !was_active
            && mouse.just_pressed(MouseButton::Left)
            && let Some(hit) = window.cursor_position().and_then(|p| {
                hit_at_layout(
                    p,
                    size,
                    &scene::FooterLayout::for_game(size, game.as_deref()),
                )
            })
        {
            match hit {
                Hit::Key(d) if !capturing_directions && !typed_frame.edited => {
                    pointer.captured = Some(d);
                    presses.push(d);
                }
                Hit::Key(_) => {}
                Hit::Speed(index) => charge += SPEED_KEYS[index].1,
                Hit::MinusHalf => minus_half = true,
                Hit::Sound => prefs.muted = !prefs.muted,
                Hit::Controls => {
                    prefs.controls_hidden = true;
                    pointer.captured = None;
                }
            }
        }
    }
    // Release capture even when the pointer has left its tile or the window.
    if !mouse.pressed(MouseButton::Left) {
        pointer.captured = None;
    }
    if !input_allowed {
        presses.clear();
        pointer.captured = None;
        chords.clear();
        motion.cancel_input();
    }
    let down = Direction::ALL.map(|d| {
        let key = KEY_CODES[d.index()];
        input_allowed
            && !capturing_directions
            && ((keyboard && keys.pressed(key) && (!typed_frame.edited || key_pressed(key)))
                || pointer.captured == Some(d))
    });
    #[cfg(target_arch = "wasm32")]
    let dt = web_playback::frame_delta();
    #[cfg(not(target_arch = "wasm32"))]
    let dt = if capture.smoke {
        1.0 / 60.0
    } else {
        time.delta_secs()
    };
    let rectangle = game
        .as_ref()
        .and_then(|game| minimap::panel(size, prefs.minimap_size, game.mode));
    let (frame, bias) = minimap::movement_frame(size, rectangle);
    motion.set_camera_bias(bias);
    if let Some(camera) = resume_camera {
        motion.resume_follow(camera, frame);
    }
    #[cfg(target_arch = "wasm32")]
    let previous_rate = text_buffer.playback_rate();
    let timed_canvas = game.as_ref().is_some_and(|game| game.mode == Mode::Canvas)
        && prefs.motion != MotionMode::None;
    #[cfg(target_arch = "wasm32")]
    let mobile_steps = if prefs.mobile_viewer {
        web_playback::take_mobile_speedups()
    } else {
        0
    };
    #[cfg(not(target_arch = "wasm32"))]
    let mobile_steps = 0;
    if !timed_canvas {
        text_buffer.reset_playback_rate();
    } else if input_allowed && !interrupt && !capture.smoke && text_buffer.playing(&motion) {
        let shift =
            focused && keyboard && keys.any_just_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        for _ in 0..mobile_steps + u8::from(shift) {
            text_buffer.speed_up();
        }
    }
    if timed_canvas
        && input_allowed
        && !interrupt
        && !capture.smoke
        && focused
        && input::plain_key(&keys)
        && !text_buffer.finishing()
        && (key_pressed(KeyCode::Enter) || key_pressed(KeyCode::NumpadEnter))
    {
        #[cfg(target_arch = "wasm32")]
        let work = web_playback::take_finish_work();
        #[cfg(not(target_arch = "wasm32"))]
        let work: Option<Motion> = None;
        if let Some(work) = work.or_else(|| text_buffer.playing(&motion).then(|| motion.clone())) {
            text_buffer.begin_finish(work);
        }
    }
    if text_buffer.finishing() {
        pointer.captured = None;
        chords.clear();
        text_buffer.advance_finish(&mut motion, prefs.motion, frame, bias, focused);
        arrival.0 = false;
        return;
    }
    #[cfg(target_arch = "wasm32")]
    if web_playback::prepare(
        &text_buffer,
        &motion,
        input_allowed && !interrupt,
        previous_rate,
        web_playback::PlaybackFrame {
            mode: prefs.motion,
            viewport: frame,
            bias,
            focused,
        },
    ) {
        pointer.captured = None;
        chords.clear();
        arrival.0 = false;
        return;
    }
    if timed_canvas && input_allowed && !interrupt && text_buffer.playback_rate() > 1 {
        pointer.captured = None;
        chords.clear();
        arrival.0 = text_buffer.advance_fast(&mut motion, dt, focused, prefs.motion, frame);
        return;
    }
    if input_allowed && text_buffer.pending() {
        pointer.captured = None;
        chords.clear();
        arrival.0 = text_buffer.advance(&mut motion, dt, focused, prefs.motion, frame);
        return;
    }
    let g_pressed = focused
        && input_allowed
        && (!capture.smoke || capture.levels)
        && key_pressed(KeyCode::KeyG)
        && !motion.replaying();
    if input_allowed && interrupt {
        // C wins over same-update movement and cycle input.
        pointer.captured = None;
        chords.clear();
        arrival.0 = motion.handle_input(
            CommandInput {
                charge,
                interrupt: true,
                ..default()
            },
            dt,
            focused,
            prefs.motion,
            frame,
        );
        return;
    }
    if (g_pressed && !motion.recording()) || motion.replaying() {
        chords.clear_chord();
    }
    let reverse_ink = focused && input_allowed && key_pressed(KeyCode::Quote);
    let boundary = (g_pressed || reverse_ink) && motion.recording();
    // Commit an older tap before G, and keep fresh same-frame taps on the
    // inside of the boundary: after an open, or before a close.
    let prior = if boundary {
        let prior = chords.resolve(0.0, &[], down, focused, true);
        chords.clear_chord();
        prior
    } else {
        Vec::new()
    };
    let typed_move = if !motion.moving() || motion.recording() {
        chords.typed.take_move()
    } else {
        None
    };
    let explicit = typed_move.is_some();
    let mut vector = None;
    let presses = if let Some(command) = typed_move {
        let input = command.input(&mut motion);
        vector = input.vector;
        input.presses
    } else if motion.replaying() || chords.typed.queued() {
        Vec::new()
    } else {
        chords.resolve(dt, &presses, down, focused, boundary)
    };
    let input = CommandInput {
        charge,
        minus_half: input_allowed && minus_half,
        reverse_ink,
        recording: motion.recording(),
        cycle: g_pressed,
        prior,
        presses,
        // Do not repeat the old direction while a new chord is collecting.
        vector,
        down: if explicit || chords.typed.queued() || chords.pending() {
            [false; 4]
        } else {
            down
        },
        ..default()
    };
    arrival.0 = motion.handle_input(input, dt, focused, prefs.motion, frame);
}

#[cfg(test)]
fn update_mission(
    time: Res<Time<Real>>,
    motion: Res<Motion>,
    mut mission: ResMut<Mission>,
    capture: Res<Capture>,
) {
    let seconds = if capture.smoke {
        1.0 / 60.0
    } else {
        time.delta_secs_f64()
    };
    mission.update(seconds, motion.landings(), motion.terrain());
}

// On web the frame that wakes from an intentional idle wait must not bill
// that wait to a newly pressed key (including full-map and clear holds).
fn web_frame_seconds(_time: &Time<Real>) -> f32 {
    #[cfg(target_arch = "wasm32")]
    {
        web_playback::frame_delta()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        _time.delta_secs()
    }
}

fn audio(
    mut commands: Commands,
    time: Res<Time<Real>>,
    prefs: Res<Preferences>,
    motion: Res<Motion>,
    arrival: Res<Arrival>,
    mut bank: ResMut<SoundBank>,
    mut voices: Query<(Entity, &mut Voice, Option<&mut AudioSink>)>,
) {
    #[cfg(target_arch = "wasm32")]
    let dt = web_playback::elapsed_delta();
    #[cfg(not(target_arch = "wasm32"))]
    let dt = time.delta_secs();
    bank.since_last += dt;
    let quiet = prefs.muted || !motion.focused;
    let mut active = 0;
    for (entity, mut voice, sink) in &mut voices {
        voice.age += dt;
        if quiet && voice.fade.is_none() {
            voice.fade = Some(0.0);
        }
        if let Some(age) = &mut voice.fade {
            // A mute/blur can wake a parked sound tail. Do not charge the
            // preceding sleep to a fade that has only just been requested.
            *age += web_frame_seconds(&time);
            if let Some(mut sink) = sink {
                sink.set_volume(Volume::Linear(0.10 * (1.0 - *age / 0.020).max(0.0)));
            }
            if *age >= 0.020 {
                commands.entity(entity).despawn();
                continue;
            }
        }
        // AudioPlayer can remain pending forever without a device. Bound that path too.
        if voice.age > 0.40 {
            commands.entity(entity).despawn();
            continue;
        }
        active += 1;
    }
    if arrival.0 && !quiet && active < 2 && bank.since_last >= 0.090 {
        let clip = bank.clips[bank.next].clone();
        bank.next = (bank.next + 1) % bank.clips.len();
        bank.since_last = 0.0;
        commands.spawn((
            AudioPlayer::new(clip),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(0.10)),
            Voice {
                age: 0.0,
                fade: None,
            },
        ));
    }
}

// World culling and the orthographic camera must use the same frame.
fn canvas_framing(pose: &motion::Pose, map: Option<&map_view::MapState>) -> (Vec2, f32) {
    if let Some(scale) = map
        .map(map_view::MapState::canvas_scale)
        .filter(|s| *s != 1.0)
    {
        return (pose.camera, scale);
    }
    #[cfg(target_arch = "wasm32")]
    return web_view::framing(pose);
    #[cfg(not(target_arch = "wasm32"))]
    (pose.camera, 1.0)
}

// Queries are disjoint by SceneNode; the camera cannot also be a scene node.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn paint(
    motion: Res<Motion>,
    chords: Res<DirectionChords>,
    mission: Res<Mission>,
    prefs: Res<Preferences>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<Pointer>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<(&mut Transform, &mut Projection), (With<Camera2d>, Without<SceneNode>)>,
    mut grid_planes: Query<
        (&GridPlane, &mut Transform, &mut Visibility),
        (Without<Camera2d>, Without<SceneNode>),
    >,
    mut grid_materials: Option<ResMut<Assets<mobile_grid::GridMaterial>>>,
    mut nodes: Query<(
        &SceneNode,
        &mut Transform,
        Option<&mut Text2d>,
        Option<&mut MeshMaterial2d<ColorMaterial>>,
    )>,
    keycaps: Res<KeycapMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut grid: ResMut<Grid>,
    game: Option<Res<Game>>,
    map: Option<Res<map_view::MapState>>,
) {
    let _span = profile::span(profile::Stage::MainPaint);
    let size = Vec2::new(window.width(), window.height());
    let fullmap = map.as_ref().is_some_and(|m| m.active);
    let footer = scene::FooterLayout::for_game(size, game.as_deref());
    let pose = crate::map_view::display_pose(map.as_deref(), motion.pose(prefs.motion.reduced()));
    // The fullmap paper is already projected in screen coordinates relative
    // to the followed pose. Leave the mobile Canvas camera parked underneath.
    let (center, scale) = if fullmap {
        (pose.camera, 1.0)
    } else {
        canvas_framing(&pose, map.as_deref())
    };
    let (transform, projection) = &mut *camera;
    transform.translation.x = center.x;
    transform.translation.y = center.y;
    if matches!(&**projection, Projection::Orthographic(ortho) if ortho.scale != scale)
        && let Projection::Orthographic(ortho) = &mut **projection
    {
        ortho.scale = scale;
    }
    let canvas = game.as_ref().is_some_and(|g| g.mode == Mode::Canvas);
    let quad = grid
        .quad
        .as_ref()
        .filter(|_| canvas && wide_canvas(scale, prefs.mobile_viewer));
    let use_mesh = quad.is_none();
    // The quad must follow a whole-cell anchor even on native desktop.
    let recycle = !use_mesh || (cfg!(target_arch = "wasm32") && canvas);
    let (bounds, anchor) = grid_frame(center, size, scale, recycle);
    // Leave both Canvas planes parked under Fullmap. Its world-layer visibility
    // is inherited rather than tied to either Canvas renderer.
    if !fullmap {
        for (plane, mut transform, mut visibility) in &mut grid_planes {
            match plane {
                GridPlane::Mesh => {
                    visibility.set_if_neq(if use_mesh {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                    if use_mesh && transform.translation.truncate() != anchor {
                        transform.translation = anchor.extend(0.0);
                    }
                }
                GridPlane::Quad => {
                    visibility.set_if_neq(if quad.is_some() {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                    if let Some(material) = quad {
                        mobile_grid::fit(
                            &mut transform,
                            grid_materials.as_deref_mut().expect("quad material assets"),
                            material,
                            anchor,
                            size * scale,
                        );
                    }
                }
            }
        }
    }
    // Web Canvas camera moves translate the existing mesh; only a new view size changes its bounds.
    if !fullmap && use_mesh && grid.bounds != Some(bounds) {
        *meshes
            .get_mut(&grid.mesh)
            .expect("grid mesh remains allocated") =
            profile::timed(profile::Stage::WorldGrid, || {
                profile::built(profile::Stage::WorldGrid, art::grid_mesh(bounds))
            });
        grid.bounds = Some(bounds);
    }
    for (node, mut transform, text, material) in &mut nodes {
        if fullmap && !matches!(node, SceneNode::Coordinates) {
            continue;
        }
        let hud = match *node {
            SceneNode::Body => {
                transform.translation = (pose.ground + Vec2::Y * 30.0).extend(10.0);
                continue;
            }
            SceneNode::Face => {
                transform.translation = pose.face.extend(0.1);
                continue;
            }
            SceneNode::Eye => {
                transform.scale.y = pose.eye_height;
                continue;
            }
            SceneNode::Coordinates => {
                let mode = game.as_ref().map_or(Mode::Hub, |game| game.mode);
                if let Some(mut text) = text {
                    let position = motion.exact_position();
                    let label = if mode.has_mission() {
                        scene::aligned_position(position, position, mission.target)
                    } else {
                        format!("{}:{}", position.axis_label(0), position.axis_label(1))
                    };
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                scene::current_coordinate_position(size, mode)
            }
            SceneNode::Counter => {
                if let Some(mut text) = text {
                    let label = chords.typed.counter_label(&motion);
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                counter_position(size)
            }
            SceneNode::HoldLabel => {
                if let Some(mut text) = text {
                    let label = motion.g_hint();
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                footer.row(2)
            }
            SceneNode::CycleLabel => {
                // Recording and playback share the row above the cycle status.
                if let Some(mut text) = text {
                    let hint = if motion.recording() {
                        "counter/; + g / nest"
                    } else {
                        "c / interrupt"
                    };
                    if text.0 != hint {
                        text.0 = hint.into();
                    }
                }
                footer.row(if motion.has_nested_cycle() { 4 } else { 3 })
            }
            SceneNode::EndCycleLabel => {
                if let Some(mut text) = text {
                    let nested = motion.nested_cycle_depth();
                    let label = format!("cycle depth / {}", nested + 1);
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                footer.row(3)
            }
            SceneNode::MinusHalfLabel => {
                scene::minus_half_position(size)
                    + Vec2::X * SPEED_AMOUNT_OFFSET * scene::ui_scale(size)
            }
            SceneNode::MinusHalfKeyLabel => scene::minus_half_position(size),
            SceneNode::ControlsLabel => footer.row(0),
            SceneNode::PenLabel => footer.pen(),
            SceneNode::LinkLabel => footer.link(),
            SceneNode::NavigationLabel => {
                if let (Some(mut text), Some(map)) = (text, map.as_deref()) {
                    // Keep the action and key aligned when the "un" prefix disappears.
                    let hint = if map.canvas_parked() {
                        "i o  zoom - +           pan   \\    follow"
                    } else {
                        "i o  zoom - +           pan   \\  unfollow"
                    };
                    if text.0 != hint {
                        text.0 = hint.into();
                    }
                }
                scene::navigation_slot(size).center()
            }
            #[cfg(any(test, target_arch = "wasm32"))]
            SceneNode::ExportLabel => footer.export(),
            #[cfg(any(test, target_arch = "wasm32"))]
            SceneNode::TextLabel => footer.text(),
            SceneNode::HubReturnLabel | SceneNode::ClearInkLabel => {
                let action = if matches!(node, SceneNode::HubReturnLabel) {
                    game::HeldAction::Hub
                } else {
                    game::HeldAction::Clear
                };
                if let Some(mut text) = text {
                    let label = game
                        .as_ref()
                        .map_or_else(String::new, |game| game.action_hint(action));
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                if action == game::HeldAction::Hub {
                    footer.row(-1)
                } else {
                    footer.clear()
                }
            }
            SceneNode::SpeedKey(_) | SceneNode::MinusHalfKey => {
                let (key, position) = match node {
                    SceneNode::SpeedKey(index) => {
                        (SPEED_KEYS[*index].0, speed_key_position(*index, size))
                    }
                    _ => (KeyCode::KeyF, scene::minus_half_position(size)),
                };
                keycaps.select(material, motion.focused && keys.pressed(key));
                position
            }
            SceneNode::SpeedKeyLabel(index) => speed_key_position(index, size),
            SceneNode::SpeedAmount(index) => {
                speed_key_position(index, size)
                    + Vec2::X * SPEED_AMOUNT_OFFSET * scene::ui_scale(size)
            }
            SceneNode::SoundLabel => {
                if let Some(mut text) = text {
                    let label = format!("m / sound {}", if prefs.muted { "off" } else { "on" });
                    if text.0 != label {
                        text.0 = label;
                    }
                }
                footer.row(1)
            }
            SceneNode::Key(d) => {
                let held = motion.focused
                    && (keys.pressed(KEY_CODES[d.index()]) || pointer.captured == Some(d));
                keycaps.select(material, held);
                key_position(d, size)
            }
            SceneNode::KeyLabel(d) => key_position(d, size),
            SceneNode::Arrow(d) => {
                key_position(d, size) + Vec2::X * DIRECTION_ARROW_OFFSET * scene::ui_scale(size)
            }
        };
        let z = if matches!(
            node,
            SceneNode::Key(_) | SceneNode::SpeedKey(_) | SceneNode::MinusHalfKey
        ) {
            100.0
        } else {
            101.0
        };
        let relative_scale = match node {
            SceneNode::SpeedKey(_) | SceneNode::MinusHalfKey => Vec3::splat(0.75),
            _ => Vec3::ONE,
        };
        transform.scale = scene::ui_scale(size) * relative_scale;
        transform.translation = (pose.camera + hud).extend(z);
    }
}

fn scripted_input(
    mut capture: ResMut<Capture>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut motion: ResMut<Motion>,
    mission: Res<Mission>,
    chords: Res<DirectionChords>,
    game: Option<Res<Game>>,
    levels: Option<Res<Levels>>,
) {
    capture.frame += 1;
    if !capture.smoke {
        return;
    }
    assert!(
        capture.frame < if capture.levels { 20000 } else { 2400 },
        "smoke: procedural missions must complete within the bounded run"
    );
    // Deterministic one-update taps: discard live OS input and release the prior tap.
    // Otherwise a real key/click or focus event can add moves to the scripted run.
    keys.reset_all();
    // Exercise both panel limits through the real I/O admission path before
    // Journey starts moving. Return to the default size before route playback.
    if !capture.levels {
        match capture.frame {
            14 | 16 | 18 | 20 => keys.press(KeyCode::Equal),
            10 | 24 | 26 | 28 => keys.press(KeyCode::Minus),
            _ => {}
        }
    }
    if capture.levels {
        level_smoke::drive(
            &mut capture,
            &mut keys,
            &motion,
            &mission,
            &chords,
            game.as_deref().expect("level smoke Game"),
            levels.as_deref().expect("level smoke catalog"),
        );
        return;
    }
    if capture.frame < 260 {
        // Real charging-key admission still works beyond nine. Excessive
        // test-only charges must clamp to 999, returning to 16:0 without
        // landing on the hub before mission playback.
        match capture.frame {
            30 | 32 | 34 => keys.press(KeyCode::KeyD),
            36 | 62 => {
                keys.press(KeyCode::KeyL);
                capture.smoke_moves += 1;
            }
            60 | 85 => motion.add_speed(5000),
            87 => {
                keys.press(KeyCode::KeyH);
                capture.smoke_moves += 1;
            }
            _ => {}
        }
        return;
    }
    if motion.moving() || chords.pending() {
        return;
    }
    if mission.completed >= 2 {
        capture.settled_frames += 1;
        return;
    }
    if capture.route_target != Some(mission.target) {
        capture.route = motion
            .terrain()
            .route(motion.cell, mission.target, 24)
            .expect("smoke: each mission must have a valid route");
        capture.route_target = Some(mission.target);
    }
    let next = capture
        .route
        .pop_front()
        .expect("smoke: exact landing must replace a reached target");
    let delta = world::relative(next, motion.cell);
    let direction = Direction::ALL
        .into_iter()
        .find(|d| d.delta() == delta)
        .expect("smoke route must use adjacent cardinal cells");
    assert!(
        !motion.terrain().blocked(next),
        "smoke: no route cell may be solid"
    );
    let key = KEY_CODES[direction.index()];
    keys.press(key);
    capture.smoke_moves += 1;
}

#[allow(clippy::too_many_arguments)]
fn capture_screen(
    mut commands: Commands,
    mut capture: ResMut<Capture>,
    motion: Res<Motion>,
    mission: Res<Mission>,
    voices: Query<&Voice>,
    game: Res<Game>,
    levels: Res<Levels>,
    prefs: Res<Preferences>,
    mut exit: MessageWriter<AppExit>,
) {
    if capture.smoke && !capture.levels && matches!(capture.frame, 12 | 22) {
        let small = capture.frame == 12;
        assert_eq!(prefs.minimap_size, if small { -1 } else { 3 });
        assert_eq!(motion.moves(), 0, "resizing must not consume moves");
        assert_eq!(motion.cycle_repeats(), 1, "resizing must not charge speed");
        if let Some(path) = capture.path.as_ref().map(|p| {
            p.with_file_name(if small {
                "minimap-small.png"
            } else {
                "minimap-large.png"
            })
        }) {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path));
        }
    }
    if capture.smoke && !capture.levels {
        let name = match capture.frame {
            35 => {
                assert_eq!(motion.cycle_repeats(), 16);
                Some("speed-16.png")
            }
            56 => {
                assert_eq!(motion.cell, [16, 0]);
                assert_eq!(motion.moves(), 1);
                Some("boost-16.png")
            }
            61 | 86 => {
                assert_eq!(motion.cycle_repeats(), MAX_COUNTER);
                None
            }
            105 => {
                let pose = motion.pose(prefs.motion.reduced());
                assert!(pose.ground.is_finite() && pose.camera.is_finite());
                assert_eq!(motion.moves(), 2);
                Some("capped-boost.png")
            }
            248 => {
                assert_eq!(motion.cell, [16, 0]);
                assert_eq!(motion.moves(), 3);
                assert_eq!(motion.cycle_repeats(), 1);
                None
            }
            _ => None,
        };
        if let Some(path) =
            name.and_then(|name| capture.path.as_ref().map(|p| p.with_file_name(name)))
        {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path));
        }
    }
    if capture.levels
        && capture.level_retry == 1
        && game.notice.starts_with("Move limit")
        && !capture.level_retry_captured
    {
        capture.level_retry_captured = true;
        if let Some(path) = capture
            .path
            .as_ref()
            .map(|p| p.with_file_name("retry-notice.png"))
        {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path));
        }
    } else if capture.levels && capture.level_retry == 2 && capture.level_retry_captured {
        capture.level_retry_captured = false;
        if let Some(path) = capture
            .path
            .as_ref()
            .map(|p| p.with_file_name("retry-reset.png"))
        {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path));
        }
    }
    if capture.levels {
        let name = if capture.cycle_stage == 4 && motion.recording() {
            assert_eq!(motion.hold_label(), "g / recording");
            assert_eq!(motion.g_hint(), "g / close cycle");
            assert_eq!(motion.cycle_depth(), 2);
            Some("cycles-recording.png")
        } else if capture.cycle_stage == 7
            && motion.replaying()
            && motion.moving()
            && !capture.cycle_playback_captured
        {
            assert_eq!(motion.moves(), 1);
            capture.cycle_playback_captured = true;
            Some("cycles-playing.png")
        } else {
            None
        };
        if let Some(path) =
            name.and_then(|name| capture.path.as_ref().map(|p| p.with_file_name(name)))
        {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path));
        }
    }
    if capture.levels
        && let Mode::Level(index) = game.mode
        && capture.level_preview != Some(index)
        && let Some(path) = capture
            .path
            .as_ref()
            .map(|p| p.with_file_name(format!("level-{:02}.png", index + 1)))
    {
        capture.level_preview = Some(index);
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }
    if capture.smoke
        && !capture.levels
        && !capture.near_target_requested
        && mission.completed == 0
        && !motion.moving()
        && mission::distance(motion.position_cell(), mission.target) <= 1
        && let Some(path) = capture
            .path
            .as_ref()
            .map(|p| p.with_file_name("near-target.png"))
    {
        capture.near_target_requested = true;
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }
    if capture.captured {
        if capture.levels {
            level_smoke::verify(&capture, &game, &levels, &motion);
            assert!(voices.iter().count() <= 2);
            info!(
                "Vimmer levels smoke passed: levels={}, batches={}, returned to spawn",
                capture.levels_seen, capture.smoke_moves
            );
        } else if capture.smoke {
            assert!(
                mission.completed >= 2,
                "smoke: two exact landings must replace their targets"
            );
            assert!(mission.last_duration.is_some_and(|seconds| seconds > 0.0));
            assert!(!motion.moving(), "smoke: released input must settle");
            assert_eq!(
                motion.moves(),
                capture.smoke_moves,
                "smoke: count one per executed move across missions"
            );
            assert!(
                !motion.terrain().blocked(motion.cell),
                "smoke: Vimmy must remain on a free cell"
            );
            assert!(
                voices.iter().count() <= 2,
                "smoke: audio voices stay bounded"
            );
            info!(
                "Vimmer mission smoke passed: completed={}, cell={:?}, last={:.2}s, moves={}",
                mission.completed,
                motion.cell,
                mission.last_duration.unwrap_or(0.0),
                motion.moves()
            );
        }
        exit.write(AppExit::Success);
    } else if !capture.requested
        && (if capture.smoke {
            capture.settled_frames >= 24
        } else {
            capture.frame >= 90
        })
        && let Some(path) = capture.path.clone()
    {
        capture.requested = true;
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path))
            .observe(|_: On<ScreenshotCaptured>, mut capture: ResMut<Capture>| {
                capture.captured = true
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_wide_canvas_keeps_the_mobile_threshold_independent() {
        for pitch in [80.0, 24.0, 16.0, 9.0, 4.0] {
            assert_eq!(wide_canvas(CELL / pitch, false), pitch <= 16.0);
        }
        for scale in [1.0, 2.0, 3.0, 5.0, 10.0, 20.0, 30.0] {
            assert_eq!(wide_canvas(scale, true), scale >= 20.0);
        }
    }

    #[test]
    fn web_grid_reuses_its_mesh_without_exposing_edges_as_the_camera_pans() {
        let phone = Vec2::new(390.0, 844.0);
        for (size, scale) in [
            (Vec2::new(1920.0, 1080.0), 1.0),
            (Vec2::new(961.0, 641.0), 1.0),
            (phone, 1.0),
            (phone, 5.0),
            (phone, 10.0),
            (phone, 20.0),
            (phone, 30.0),
        ] {
            let (initial, _) = grid_frame(Vec2::ZERO, size, scale, true);
            for center in [
                Vec2::new(39.9, -40.0),
                Vec2::new(-40.1, 120.0),
                Vec2::new(1_234.0, -5_678.0),
            ] {
                let (bounds, anchor) = grid_frame(center, size, scale, true);
                assert_eq!(bounds, initial);
                assert_eq!((anchor / CELL).fract(), Vec2::ZERO);
                let [left, right, bottom, top] = bounds.map(|edge| edge as f32 * CELL);
                let mesh_min = anchor + Vec2::new(left + 40.0, bottom - 10.0);
                let mesh_max = anchor + Vec2::new(right + 40.0, top - 10.0);
                let half = size * (0.5 * scale);
                assert!(mesh_min.cmple(center - half).all());
                assert!(mesh_max.cmpge(center + half).all());
            }
        }
    }

    pub(super) fn input_app() -> App {
        let mut app = App::new();
        input::install_typed_directions(&mut app);
        app.add_message::<bevy::window::WindowEvent>()
            .init_resource::<Time<Real>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Pointer>()
            .init_resource::<map_view::MapState>()
            .init_resource::<DirectionChords>()
            .init_resource::<buffer::TextBuffer>()
            .init_resource::<Preferences>()
            .init_resource::<Motion>()
            .init_resource::<Arrival>()
            .init_resource::<Capture>()
            .add_systems(Update, drive.in_set(CanvasSystems::Play));
        app.world_mut().spawn((
            Window {
                resolution: (960, 640).into(),
                focused: true,
                ..default()
            },
            PrimaryWindow,
        ));
        app
    }

    pub(super) fn advance(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.update();
        if let Some(mut keys) = app.world_mut().get_resource_mut::<ButtonInput<KeyCode>>() {
            keys.clear();
        }
        if let Some(mut mouse) = app
            .world_mut()
            .get_resource_mut::<ButtonInput<MouseButton>>()
        {
            mouse.clear();
        }
    }

    fn finish_active_travel(app: &mut App) {
        for _ in 0..200 {
            let remaining = app.world().resource::<Motion>().remaining_seconds();
            if remaining == 0.0 {
                return;
            }
            advance(app, remaining.min(1.0 / 120.0));
        }
        panic!("active travel must finish within its capped duration");
    }

    pub(super) fn window_mut(app: &mut App) -> Mut<'_, Window> {
        let mut query = app.world_mut().query::<&mut Window>();
        query.single_mut(app.world_mut()).unwrap()
    }

    pub(super) fn mission_app(terrain: Terrain, target: Cell, reduced: bool) -> App {
        let mut app = input_app();
        let mut mission = Mission::new(&terrain, [0, 0]);
        mission.target = target;
        app.insert_resource(Motion::new(terrain))
            .insert_resource(mission)
            .add_systems(Update, update_mission.after(drive));
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::from_reduced(reduced);
        app
    }

    pub(super) fn mode_app(mode: Mode) -> App {
        let mut app = input_app();
        let levels = Levels(vec![
            level::Level::parse(
                r#"{"id":"budget","name":"Budget","order":0,"max_moves":1,"map":["S...T"]}"#,
            )
            .unwrap(),
        ]);
        let mut game = Game::new(DEFAULT_SEED);
        let mut motion = Motion::default();
        let mut mission = Mission::fixed([0, 0]);
        game.enter(mode, &levels, &mut motion, &mut mission);
        app.insert_resource(game)
            .insert_resource(levels)
            .insert_resource(motion)
            .insert_resource(mission)
            .add_systems(
                Update,
                game::update.after(drive).in_set(CanvasSystems::Play),
            );
        app
    }

    pub(super) fn tap(app: &mut App, keys: &[KeyCode]) {
        for &key in keys {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        advance(app, 0.0);
        for &key in keys {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        advance(app, 0.0); // Release resolves a short direction tap.
        advance(app, motion::STEP_SECONDS);
    }

    pub(super) fn start_recording(app: &mut App) {
        // Release a possible older physical hold, then send one fresh G edge.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyG);
        advance(app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        advance(app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyG);
        advance(app, 0.0);
    }

    pub(super) fn finish_recording(app: &mut App) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyG);
        advance(app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        advance(app, 0.0);
    }

    #[test]
    fn ecs_g_hint_follows_recording_and_playback_from_real_key_edges() {
        for reduced in [false, true] {
            let mut app = input_app();
            app.insert_resource(Motion::new(Terrain::empty()));
            app.world_mut().resource_mut::<Preferences>().motion =
                MotionMode::from_reduced(reduced);
            let assert_g = |app: &App, expected: &str| {
                assert_eq!(app.world().resource::<Motion>().hold_label(), expected);
            };
            assert_g(&app, "g / record");
            start_recording(&mut app);
            assert_g(&app, "g / recording");
            tap(&mut app, &[KeyCode::KeyL]);
            assert_g(&app, "g / recorded 1");
            tap(&mut app, &[KeyCode::KeyH, KeyCode::KeyK]);
            assert_g(&app, "g / recorded 2");
            finish_recording(&mut app);
            assert_g(&app, "g / playing 2");
            advance(&mut app, motion::STEP_SECONDS);
            assert_g(&app, "g / playing 1");
            advance(&mut app, motion::STEP_SECONDS);
            assert_g(&app, "g / record");
            start_recording(&mut app);
            finish_recording(&mut app); // Empty recording has nothing to play.
            assert_g(&app, "g / record");
        }
    }

    #[test]
    fn ecs_g_hint_shows_the_next_cycle_action() {
        let mut app = input_app();
        let hint = |app: &App| app.world().resource::<Motion>().g_hint();
        assert_eq!(hint(&app), "g / cycle");
        tap(&mut app, &[KeyCode::KeyD]);
        assert_eq!(hint(&app), "g / cycle");
        start_recording(&mut app);
        assert_eq!(hint(&app), "g / play");
        tap(&mut app, &[KeyCode::KeyD]);
        assert_eq!(hint(&app), "g / cycle");
        tap(&mut app, &[KeyCode::KeyG]);
        assert_eq!(hint(&app), "g / close cycle");
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyG]);
        assert_eq!(hint(&app), "g / play");
        finish_recording(&mut app);
        assert_eq!(hint(&app), "g / playing 36");
        for _ in 0..40 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [36, 0]);
        assert_eq!(motion.moves(), 1);
        assert_eq!(motion.last_move_text(), Some("dgdglgg"));
        assert_eq!(hint(&app), "g / cycle");
    }

    #[test]
    fn ecs_g_is_an_edge_only_toggle_and_modifiers_work_after_its_key_is_released() {
        for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
            let mut app = mission_app(Terrain::empty(), [1, 0], false);
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyG);
            advance(&mut app, 0.0);
            for _ in 0..3 {
                advance(&mut app, 0.1);
            }
            assert!(app.world().resource::<Motion>().recording());
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyG);
            advance(&mut app, 0.1);
            assert!(app.world().resource::<Motion>().recording());
            assert!(
                !app.world()
                    .resource::<ButtonInput<KeyCode>>()
                    .pressed(KeyCode::KeyG)
            );
            tap(&mut app, &[KeyCode::KeyF, KeyCode::KeyG]);
            assert_eq!(app.world().resource::<Motion>().cycle_depth(), 1);
            for _ in 0..2 {
                tap(&mut app, &[KeyCode::KeyF]);
                assert_eq!(app.world().resource::<Motion>().distance_label(), "0.5");
                tap(&mut app, &[KeyCode::KeyL]);
            }
            tap(&mut app, &[KeyCode::KeyG]);
            assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
            // The second key-down stops; keeping G physically held afterward
            // must not restart recording when playback finishes.
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyG);
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<Motion>().recording());
            for _ in 0..8 {
                advance(&mut app, 0.1);
            }
            let motion = app.world().resource::<Motion>();
            assert_eq!(motion.cell, [1, 0]);
            assert_eq!(motion.moves(), 1);
            assert!(!motion.recording() && !motion.replaying());
            assert_eq!(app.world().resource::<Mission>().completed, 1);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyG);
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<Motion>().recording());
        }
    }

    #[test]
    fn ecs_recording_hints_follow_the_toggle_not_the_physical_g_key() {
        for mode in [MotionMode::Full, MotionMode::Reduced, MotionMode::None] {
            let mut app = input_app();
            app.world_mut().resource_mut::<Preferences>().motion = mode;
            app.add_systems(Update, hud::apply_visibility.after(drive));
            let hints = [
                SceneNode::CycleLabel,
                SceneNode::EndCycleLabel,
                SceneNode::MinusHalfLabel,
            ]
            .map(|node| app.world_mut().spawn((node, Visibility::Inherited)).id());
            start_recording(&mut app);
            assert!(
                !app.world()
                    .resource::<ButtonInput<KeyCode>>()
                    .pressed(KeyCode::KeyG)
            );
            for (entity, visible) in hints.into_iter().zip([true, false, true]) {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    })
                );
            }
            tap(&mut app, &[KeyCode::KeyF, KeyCode::KeyG]);
            for entity in hints {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&Visibility::Inherited)
                );
            }
            tap(&mut app, &[KeyCode::Tab]);
            for entity in hints {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&Visibility::Hidden)
                );
            }
            tap(&mut app, &[KeyCode::Tab]);
            tap(&mut app, &[KeyCode::KeyL]);
            tap(&mut app, &[KeyCode::KeyG]);
            finish_recording(&mut app);
            for (entity, visible) in hints.into_iter().zip([false, false, true]) {
                assert_eq!(
                    app.world().get::<Visibility>(entity),
                    Some(&if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    })
                );
            }
        }
    }

    #[test]
    fn ecs_focus_loss_cancels_latched_recording_without_rearming_on_return() {
        let mut app = input_app();
        app.insert_resource(Motion::new(Terrain::empty()));
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyL]);
        assert_eq!(
            app.world().resource::<Motion>().hold_label(),
            "g / recorded 1"
        );
        window_mut(&mut app).focused = false;
        advance(&mut app, 0.01);
        assert!(!app.world().resource::<Motion>().recording());
        window_mut(&mut app).focused = true;
        advance(&mut app, 0.2);
        assert_eq!(app.world().resource::<Motion>().hold_label(), "g / record");
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        tap(&mut app, &[KeyCode::KeyL]);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        assert!(!app.world().resource::<Motion>().recording());
    }

    #[test]
    fn ecs_c_interrupts_cycle_playback_and_requires_fresh_movement() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [1, 0], reduced);
            for key in [KeyCode::KeyS, KeyCode::KeyG, KeyCode::KeyL, KeyCode::KeyK] {
                tap(&mut app, &[key]);
            }
            finish_recording(&mut app);
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                for key in [KeyCode::KeyC, KeyCode::KeyL, KeyCode::KeyG] {
                    keys.press(key);
                }
            }
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<Arrival>().0);
            for _ in 0..5 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let m = app.world().resource::<Motion>();
            let stopped = if reduced { 1 } else { 0 };
            assert_eq!(m.cell, [stopped, 0]);
            assert_eq!(m.moves(), 1);
            assert!(!m.moving() && !m.recording() && !m.replaying());
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            for key in [KeyCode::KeyL, KeyCode::KeyG] {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(key);
            }
            advance(&mut app, 0.0);
            tap(&mut app, &[KeyCode::KeyL]); // C is still held: only its edge interrupts.
            assert_eq!(app.world().resource::<Motion>().cell, [stopped + 1, 0]);
            assert_eq!(app.world().resource::<Motion>().moves(), 2);
        }
    }

    #[test]
    fn ecs_c_snaps_forward_from_the_last_rendered_position() {
        let mut app = mission_app(Terrain::empty(), [-4, 0], false);
        tap(&mut app, &[KeyCode::KeyD]); // Six-cell move reserved.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyH);
        advance(&mut app, 0.0);
        advance(&mut app, input::CHORD_SECONDS);
        advance(&mut app, motion::STEP_SECONDS * 0.45);
        let before = app.world().resource::<Motion>().pose(false);
        assert!((before.ground.x / CELL + 2.5515).abs() < 0.001);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyC);
        advance(&mut app, motion::STEP_SECONDS); // This elapsed time must not finish the move.
        let stopped = world::Position::whole([-3, 0]);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.position(), stopped);
        assert_eq!(motion.moves(), 1);
        assert_eq!(app.world().resource::<Mission>().completed, 0);
        assert!(!app.world().resource::<Arrival>().0);
        for _ in 0..4 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        assert_eq!(
            app.world().resource::<Motion>().position(),
            stopped,
            "old held H must not restart motion"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyH);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(
            app.world().resource::<Motion>().position().whole_cell(),
            Some([-4, 0])
        );
        assert_eq!(app.world().resource::<Mission>().completed, 1);
    }

    #[test]
    fn ecs_c_landings_select_modes_return_to_hub_and_retry_spent_levels() {
        let mut app = mode_app(Mode::Hub);
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            motion.add_speed(3); // Four-cell path crosses the Levels entry at two.
            motion.tick(
                0.0,
                &[Direction::Right],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
            motion.tick(
                motion::STEP_SECONDS * 0.5,
                &[],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyC);
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));

        for elapsed in [0.0, 0.5] {
            let mut app = mode_app(Mode::Level(0));
            {
                let mut motion = app.world_mut().resource_mut::<Motion>();
                motion.add_speed(3);
                motion.tick(
                    0.0,
                    &[Direction::Right],
                    [false; 4],
                    true,
                    false,
                    Vec2::splat(1000.0),
                );
                motion.tick(
                    motion::STEP_SECONDS * elapsed,
                    &[],
                    [false; 4],
                    true,
                    false,
                    Vec2::splat(1000.0),
                );
            }
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyC);
            advance(&mut app, 0.0);
            assert_eq!(
                app.world().resource::<Game>().mode,
                Mode::Level(0),
                "zero-distance stop is not a hub return"
            );
            assert!(
                app.world()
                    .resource::<Game>()
                    .notice
                    .starts_with("Move limit")
            );
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            assert_eq!(
                app.world().resource::<Motion>().cell,
                [if elapsed == 0.0 { 0 } else { 2 }, 0]
            );
        }

        let mut app = mode_app(Mode::Journey);
        {
            let mut motion = app.world_mut().resource_mut::<Motion>();
            motion.cell = [3, 0];
            motion.add_speed(5);
            motion.tick(
                0.0,
                &[Direction::Left],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
            motion.tick(
                motion::STEP_SECONDS * 0.5,
                &[],
                [false; 4],
                true,
                false,
                Vec2::splat(1000.0),
            );
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyC);
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
    }

    #[test]
    fn ecs_c_cancels_pending_chords_on_the_recording_stop_toggle() {
        {
            let mut app = input_app();
            tap(&mut app, &[KeyCode::KeyS]);
            tap(&mut app, &[KeyCode::KeyG]);
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::KeyL);
            }
            advance(&mut app, 0.0);
            assert!(app.world().resource::<DirectionChords>().pending());
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::KeyC);
                keys.press(KeyCode::KeyG);
            }
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<DirectionChords>().pending());
            for _ in 0..5 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let m = app.world().resource::<Motion>();
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            assert!(!m.moving() && !m.recording() && !m.replaying());
        }
    }

    #[test]
    fn ecs_c_is_ignored_without_focus_and_clears_pointer_capture_when_admitted() {
        let mut app = input_app();
        app.insert_resource(Motion::new(Terrain::empty()));
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyL]);
        tap(&mut app, &[KeyCode::KeyK]);
        finish_recording(&mut app);
        window_mut(&mut app).focused = false;
        tap(&mut app, &[KeyCode::KeyC]);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 1]);
        assert!(!app.world().resource::<Motion>().replaying());
        window_mut(&mut app).focused = true;
        // The unfocused C edge must not cancel a freshly started recording.
        start_recording(&mut app);
        assert!(app.world().resource::<Motion>().recording());
        // C remains interruption on the stop-toggle update too.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        app.world_mut().resource_mut::<Pointer>().captured = Some(Direction::Right);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyC);
        advance(&mut app, 0.0);
        assert!(app.world().resource::<Pointer>().captured.is_none());
        for _ in 0..4 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        assert!(!app.world().resource::<Motion>().moving());
        assert!(!app.world().resource::<Motion>().recording());
    }

    #[test]
    fn ecs_f_subtracts_half_and_preserves_recording_and_chords() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [1, 0], reduced);
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyA]); // Counter 2.
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().resource::<Motion>().distance_label(), "1.5");
            tap(&mut app, &[KeyCode::KeyF]);
            assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
            tap(&mut app, &[KeyCode::KeyL]); // One whole cell, consumed and reset.
            assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.press(KeyCode::KeyH);
            }
            advance(&mut app, 0.0);
            assert!(app.world().resource::<DirectionChords>().pending());
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyF);
            advance(&mut app, 0.0);
            assert!(app.world().resource::<DirectionChords>().pending());
            assert!(app.world().resource::<Motion>().recording());
            assert_eq!(app.world().resource::<Motion>().distance_label(), "0.5");
            advance(&mut app, 0.0); // Holding F does not subtract again.
            assert_eq!(app.world().resource::<Motion>().distance_label(), "0.5");
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyH);
            advance(&mut app, 0.0);
            finish_recording(&mut app);
            for _ in 0..3 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let m = app.world().resource::<Motion>();
            assert_eq!(m.exact_position().axis_label(0), "0.5");
            assert_eq!(m.moves(), 1);
            assert!(!m.recording() && !m.replaying());
            assert_eq!(app.world().resource::<Mission>().completed, 0);
        }
    }

    #[test]
    fn ecs_g_then_f_direction_records_half_and_c_alone_still_interrupts() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [1, 0], reduced);
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyF, KeyCode::KeyL]);
            assert!(app.world().resource::<Motion>().recording());
            finish_recording(&mut app);
            advance(&mut app, motion::STEP_SECONDS);
            let m = app.world().resource::<Motion>();
            assert_eq!(m.exact_position().axis_label(0), "0.5");
            assert_eq!(m.moves(), 1);
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyF]);
            tap(&mut app, &[KeyCode::KeyL]);
            finish_recording(&mut app);
            advance(&mut app, motion::STEP_SECONDS);
            assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
            assert_eq!(app.world().resource::<Mission>().completed, 1);
            tap(&mut app, &[KeyCode::KeyD]);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyL);
            advance(&mut app, input::CHORD_SECONDS);
            advance(&mut app, input::CHORD_SECONDS);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyC);
            advance(&mut app, 0.0);
            assert!(!app.world().resource::<Motion>().moving());
        }
    }

    #[test]
    fn ecs_g_f_is_ignored_unfocused_and_does_not_interrupt_an_active_step() {
        let mut app = input_app();
        app.insert_resource(Motion::new(Terrain::empty()));
        window_mut(&mut app).focused = false;
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyF]);
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
        finish_recording(&mut app);
        window_mut(&mut app).focused = true;
        assert!(!app.world().resource::<Motion>().recording());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyG);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyD]);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, input::CHORD_SECONDS);
        advance(&mut app, input::CHORD_SECONDS);
        assert!(app.world().resource::<Motion>().moving());
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyG);
            keys.press(KeyCode::KeyF);
        }
        advance(&mut app, 0.0);
        assert!(app.world().resource::<Motion>().moving());
        assert!(app.world().resource::<Motion>().recording());
        assert_eq!(app.world().resource::<Motion>().distance_label(), "1");
    }

    #[test]
    fn ecs_c_uses_the_nearest_live_landing_and_spent_batches_still_retry() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [1, 0], reduced);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyL);
            advance(&mut app, input::CHORD_SECONDS);
            advance(&mut app, input::CHORD_SECONDS);
            advance(&mut app, motion::STEP_SECONDS * 0.75);
            tap(&mut app, &[KeyCode::KeyC]);
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            assert_eq!(app.world().resource::<Mission>().completed, 1);

            let mut app = mode_app(Mode::Level(0));
            app.world_mut().resource_mut::<Preferences>().motion =
                MotionMode::from_reduced(reduced);
            advance(&mut app, 0.0);
            for key in [KeyCode::KeyS, KeyCode::KeyG, KeyCode::KeyL] {
                tap(&mut app, &[key]);
            }
            finish_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyC]);
            let game = app.world().resource::<Game>();
            assert!(game.transitioning());
            assert!(game.notice.starts_with("Move limit"));
        }
    }

    #[test]
    fn ecs_ten_cycles_follow_the_example_and_count_once() {
        for reduced in [false, true] {
            let mut app = input_app();
            app.world_mut().resource_mut::<Preferences>().motion =
                MotionMode::from_reduced(reduced);
            start_recording(&mut app);
            tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 10);
            tap(&mut app, &[KeyCode::KeyG]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
            for key in [KeyCode::KeyH, KeyCode::KeyJ, KeyCode::KeyK, KeyCode::KeyL] {
                tap(&mut app, &[KeyCode::KeyD]);
                tap(&mut app, &[key]);
            }
            tap(&mut app, &[KeyCode::KeyG]);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
            finish_recording(&mut app);
            for _ in 0..42 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let m = app.world().resource::<Motion>();
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 1);
            assert!(!m.moving() && !m.replaying());
        }
    }

    #[test]
    fn ecs_nested_cycles_complete_levels_only_after_the_last_repetition() {
        for reduced in [false, true] {
            let mut app = mode_app(Mode::Level(0));
            app.world_mut().resource_mut::<Preferences>().motion =
                MotionMode::from_reduced(reduced);
            advance(&mut app, 0.0);
            for key in [
                KeyCode::KeyA,
                KeyCode::KeyG,
                KeyCode::KeyA,
                KeyCode::KeyG,
                KeyCode::KeyL,
                KeyCode::KeyG,
            ] {
                tap(&mut app, &[key]);
            }
            finish_recording(&mut app); // Auto-close the outer loop: 2 * 2 right steps.
            for _ in 0..3 {
                assert!(!app.world().resource::<Game>().transitioning());
                assert_eq!(app.world().resource::<Motion>().moves(), 1);
                advance(&mut app, motion::STEP_SECONDS);
            }
            if !reduced {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let game = app.world().resource::<Game>();
            assert!(game.transitioning());
            assert!(game.notice.starts_with("Complete"));
            assert_eq!(game.attempt, 1);
        }
    }

    #[test]
    fn ecs_cycle_missions_ignore_intermediate_iterations_and_a_cycle_endpoint_before_a_suffix() {
        for reduced in [false, true] {
            for target in [[1, 0], [2, 0], [2, -1]] {
                let mut app = mission_app(Terrain::empty(), target, reduced);
                start_recording(&mut app);
                for key in [
                    KeyCode::KeyA,
                    KeyCode::KeyG,
                    KeyCode::KeyL,
                    KeyCode::KeyG,
                    KeyCode::KeyJ,
                ] {
                    tap(&mut app, &[key]);
                }
                finish_recording(&mut app);
                for _ in 0..5 {
                    advance(&mut app, motion::STEP_SECONDS);
                }
                assert_eq!(app.world().resource::<Motion>().cell, [2, -1]);
                assert_eq!(app.world().resource::<Motion>().moves(), 1);
                assert_eq!(
                    app.world().resource::<Mission>().completed,
                    u64::from(target == [2, -1])
                );
            }
        }
    }

    #[test]
    fn ecs_cycle_boundaries_flush_older_chords_without_losing_body_or_suffix_taps() {
        for closing in [false, true] {
            let mut app = input_app();
            start_recording(&mut app);
            if closing {
                tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyG]);
            }
            // Leave an older right chord pending just before G.
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyL);
            advance(&mut app, 0.0);
            assert!(app.world().resource::<DirectionChords>().pending());
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyL);
            if closing {
                tap(&mut app, &[KeyCode::KeyG, KeyCode::KeyK]);
            } else {
                tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyG, KeyCode::KeyK]);
                tap(&mut app, &[KeyCode::KeyG]);
            }
            finish_recording(&mut app);
            for _ in 0..8 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            let expected = if closing { [2, 2] } else { [1, 2] };
            let m = app.world().resource::<Motion>();
            assert_eq!(m.cell, expected);
            assert_eq!(m.moves(), 1);
            assert!(!m.moving() && !m.replaying());
        }
    }

    #[test]
    fn ecs_old_cycle_keys_do_not_interfere_with_pending_diagonal_chords() {
        let mut app = input_app();
        start_recording(&mut app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.0);
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyU);
            keys.press(KeyCode::KeyP);
            keys.press(KeyCode::KeyK);
        }
        advance(&mut app, 0.02);
        assert!(app.world().resource::<DirectionChords>().pending());
        for key in [KeyCode::KeyL, KeyCode::KeyK, KeyCode::KeyU, KeyCode::KeyP] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        advance(&mut app, 0.0);
        assert!(app.world().resource::<Motion>().recording());
        finish_recording(&mut app);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 1]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
    }

    #[test]
    fn ecs_same_update_charge_g_direction_records_until_the_second_g_tap() {
        let mut app = input_app();
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            for key in [KeyCode::KeyG, KeyCode::KeyS, KeyCode::KeyL] {
                keys.press(key);
                keys.release(key);
            }
        }
        advance(&mut app, 0.0);
        assert!(app.world().resource::<Motion>().recording());
        finish_recording(&mut app);
        for _ in 0..6 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        let m = app.world().resource::<Motion>();
        assert_eq!(m.cell, [4, 0]);
        assert_eq!(m.cycle_repeats(), 1);
        assert_eq!(m.moves(), 1);
        assert!(!m.moving() && !m.replaying());
    }

    #[test]
    fn ecs_g_is_edge_only_and_ignored_during_replay() {
        let mut app = input_app();
        tap(&mut app, &[KeyCode::KeyS]);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 4);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        advance(&mut app, 0.0);
        for _ in 0..5 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        assert_eq!(
            app.world().resource::<Motion>().hold_label(),
            "g / recording"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyG);
        tap(&mut app, &[KeyCode::KeyL]);
        finish_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyD, KeyCode::KeyG]);
        for _ in 0..6 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        let m = app.world().resource::<Motion>();
        assert_eq!(m.cell, [4, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.cycle_repeats(), 6); // Replay charging is reserved for a future live move.
        assert!(!m.recording() && !m.replaying());
    }

    #[test]
    fn ecs_minimap_resize_is_one_step_per_press_and_does_not_change_play_state() {
        let mut app = mode_app(Mode::Journey);
        advance(&mut app, 0.0);
        app.world_mut().resource_mut::<Motion>().add_speed(3);
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::ShiftLeft);
            keys.press(KeyCode::Equal);
        }
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 1);
        tap(&mut app, &[KeyCode::NumpadAdd]); // An overlapping alias is not a new zoom press.
        advance(&mut app, 1.0);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 1);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Equal);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::ShiftLeft);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::NumpadSubtract]);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 0);
        tap(&mut app, &[KeyCode::Equal, KeyCode::Minus]);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 0);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.cycle_repeats(), 4);
        assert_eq!(app.world().resource::<Mission>().completed, 0);
        window_mut(&mut app).focused = false;
        tap(&mut app, &[KeyCode::Equal]);
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 0);
        window_mut(&mut app).focused = true;
        for _ in 0..8 {
            tap(&mut app, &[KeyCode::Minus]);
        }
        assert_eq!(app.world().resource::<Preferences>().minimap_size, -1);
        for _ in 0..8 {
            tap(&mut app, &[KeyCode::Equal]);
        }
        assert_eq!(app.world().resource::<Preferences>().minimap_size, 3);
    }

    #[test]
    fn ecs_minimap_resize_preserves_a_recorded_batch() {
        let mut app = mode_app(Mode::Journey);
        advance(&mut app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyL]);
        let before = app.world().resource::<Motion>().hold_label();
        tap(&mut app, &[KeyCode::Equal]);
        tap(&mut app, &[KeyCode::Minus]);
        let motion = app.world().resource::<Motion>();
        assert!(motion.recording());
        assert_eq!(motion.hold_label(), before);
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 0);
        finish_recording(&mut app);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [2, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
    }

    #[test]
    fn ecs_return_to_hub_clears_batch_chords_and_old_holds_but_keeps_preferences() {
        for mode in [Mode::Journey, Mode::Level(0)] {
            for reduced in [false, true] {
                let mut app = mode_app(mode);
                {
                    let mut prefs = app.world_mut().resource_mut::<Preferences>();
                    prefs.motion = crate::motion::MotionMode::from_reduced(reduced);
                    prefs.minimap_size = 2;
                    prefs.muted = true;
                }
                advance(&mut app, 0.0);
                assert_eq!(app.world().resource::<Game>().mode, mode);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(KeyCode::KeyG);
                advance(&mut app, 0.0);
                tap(&mut app, &[KeyCode::KeyL]);
                tap(&mut app, &[KeyCode::KeyH]);
                finish_recording(&mut app);
                // A physical direction held during playback must not leak into
                // the newly entered hub without a fresh press.
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(KeyCode::KeyH);
                for _ in 0..4 {
                    advance(&mut app, motion::STEP_SECONDS);
                }
                if matches!(mode, Mode::Level(_)) {
                    assert_eq!(app.world().resource::<Game>().mode, mode);
                    advance(&mut app, 1.0); // The spent origin batch retries, not returns.
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .press(KeyCode::Escape);
                    advance(&mut app, 0.0);
                    for _ in 0..4 {
                        advance(&mut app, 0.25);
                    }
                }
                assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
                assert_eq!(app.world().resource::<Motion>().cell, game::HUB_ENTRY);
                assert_eq!(app.world().resource::<Motion>().moves(), 0);
                assert!(!app.world().resource::<Motion>().replaying());
                assert!(!app.world().resource::<DirectionChords>().pending());
                assert_eq!(app.world().resource::<Pointer>().captured, None);
                assert!(!app.world().resource::<Arrival>().0);
                let prefs = app.world().resource::<Preferences>();
                assert_eq!(prefs.minimap_size, 2);
                assert_eq!(prefs.motion.reduced(), reduced);
                assert!(prefs.muted);
                advance(&mut app, 1.0);
                assert_eq!(app.world().resource::<Motion>().cell, game::HUB_ENTRY);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(KeyCode::KeyH);
                advance(&mut app, 0.0);
                tap(&mut app, &[KeyCode::KeyH]);
                tap(&mut app, &[KeyCode::KeyH]);
                assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
                assert_eq!(app.world().resource::<Motion>().cell, game::JOURNEY_PORTAL);
                // The old Journey entry is now ordinary hub floor.
            }
        }
    }

    #[test]
    fn ecs_mode_selection_clears_held_keys_and_does_not_charge_the_first_level() {
        let mut app = mode_app(Mode::Hub);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.0);
        for _ in 0..12 {
            advance(&mut app, 0.05);
        }
        assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        assert_eq!(app.world().resource::<Game>().attempt, 1);
    }

    #[test]
    fn ecs_level_retry_ignores_transition_input_and_clears_all_attempt_state() {
        let mut app = mode_app(Mode::Level(0));
        tap(&mut app, &[KeyCode::KeyL]);
        assert!(
            app.world().resource::<Game>().transitioning(),
            "one failed move must retry without another key press"
        );
        for key in [KeyCode::KeyG, KeyCode::KeyL, KeyCode::KeyD] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        advance(&mut app, 1.0);
        advance(&mut app, 0.2); // Old physical holds cannot start a new attempt.
        assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
        assert_eq!(app.world().resource::<Game>().attempt, 2);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 0]);
        assert_eq!(motion.moves(), 0);
        assert_eq!(motion.cycle_repeats(), 1);
        assert!(!motion.recording());
        assert!(!motion.replaying());
        assert!(!app.world().resource::<DirectionChords>().pending());
        assert_eq!(app.world().resource::<Pointer>().captured, None);
    }

    #[test]
    fn ecs_failed_one_move_batch_restarts_automatically_after_playback() {
        for reduced in [false, true] {
            let mut app = mode_app(Mode::Level(0));
            app.world_mut().resource_mut::<Preferences>().motion =
                MotionMode::from_reduced(reduced);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyG);
            advance(&mut app, 0.0);
            tap(&mut app, &[KeyCode::KeyL]);
            tap(&mut app, &[KeyCode::KeyL]);
            assert!(!app.world().resource::<Game>().transitioning());
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
            finish_recording(&mut app);
            assert!(!app.world().resource::<Game>().transitioning());
            for _ in 0..3 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            assert!(
                app.world()
                    .resource::<Game>()
                    .notice
                    .starts_with("Move limit")
            );
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            assert_eq!(app.world().resource::<Game>().attempt, 1);
            // Timer alone completes the restart; no direction input is sent.
            advance(&mut app, 1.0);
            assert_eq!(app.world().resource::<Game>().mode, Mode::Level(0));
            assert_eq!(app.world().resource::<Game>().attempt, 2);
            assert_eq!(app.world().resource::<Motion>().cell, game::HUB_ENTRY);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
        }
    }

    #[test]
    fn scripted_move_count_is_isolated_from_live_keyboard_and_mouse_input() {
        let mut app = input_app();
        let terrain = Terrain::empty();
        let mission = Mission::new(&terrain, [0, 0]);
        let expected = *terrain
            .route([0, 0], mission.target, 24)
            .unwrap()
            .front()
            .unwrap();
        app.insert_resource(mission)
            .add_systems(Update, scripted_input.before(drive));
        {
            let mut capture = app.world_mut().resource_mut::<Capture>();
            capture.smoke = true;
            capture.frame = 259;
        }
        for key in [KeyCode::KeyH, KeyCode::KeyS, KeyCode::KeyM] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        let p = key_position(Direction::Down, Vec2::new(960.0, 640.0));
        window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 1.0 / 60.0);
        for _ in 0..10 {
            advance(&mut app, 1.0 / 60.0);
        }
        assert_eq!(app.world().resource::<Motion>().cell, expected);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        assert_eq!(app.world().resource::<Capture>().smoke_moves, 1);
        assert!(!app.world().resource::<Preferences>().muted);
        assert_eq!(app.world().resource::<Pointer>().captured, None);
    }

    #[test]
    fn ecs_passing_over_target_does_not_complete_but_exact_landing_replaces_it() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [2, 0], reduced);
            advance(&mut app, 1.0);
            tap(&mut app, &[KeyCode::KeyS, KeyCode::KeyL]);
            assert_eq!(app.world().resource::<Motion>().cell, [4, 0]);
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            assert_eq!(app.world().resource::<Mission>().target, [2, 0]);
            tap(&mut app, &[KeyCode::KeyH]);
            assert_eq!(app.world().resource::<Mission>().completed, 0);
            tap(&mut app, &[KeyCode::KeyH]);
            let mission = app.world().resource::<Mission>();
            assert_eq!(mission.completed, 1);
            assert_ne!(mission.target, [2, 0]);
            assert!(mission.last_duration.is_some_and(|s| s >= 1.0));
            advance(&mut app, 0.2);
            assert_eq!(app.world().resource::<Mission>().completed, 1);
            assert_eq!(app.world().resource::<Motion>().moves(), 3);
        }
    }

    #[test]
    fn ecs_held_blocked_axis_does_not_prevent_moving_on_the_open_axis() {
        for reduced in [false, true] {
            for (wall, held, added, target) in [
                ([1, 0], KeyCode::KeyL, KeyCode::KeyK, [0, 1]),
                ([0, 1], KeyCode::KeyK, KeyCode::KeyL, [1, 0]),
            ] {
                let mut app = mission_app(Terrain::blocks([wall]), target, reduced);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(held);
                advance(&mut app, 0.0);
                advance(&mut app, input::CHORD_SECONDS);
                assert!(!app.world().resource::<Motion>().moving());
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(added);
                advance(&mut app, 0.0);
                advance(&mut app, input::CHORD_SECONDS);
                assert!(app.world().resource::<Motion>().moving());
                for key in [held, added] {
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .release(key);
                }
                advance(&mut app, motion::STEP_SECONDS);
                assert_eq!(app.world().resource::<Motion>().cell, target);
                assert_eq!(app.world().resource::<Mission>().completed, 1);
            }
        }
    }

    #[test]
    fn ecs_obstacle_clipped_endpoint_can_complete_a_mission() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::blocks([[3, 0]]), [2, 0], reduced);
            tap(&mut app, &[KeyCode::KeyS, KeyCode::KeyD, KeyCode::KeyL]);
            assert_eq!(app.world().resource::<Motion>().cell, [2, 0]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
            assert_eq!(app.world().resource::<Mission>().completed, 1);
        }
    }

    #[test]
    fn ecs_mission_timer_includes_unfocused_real_time() {
        let mut app = mission_app(Terrain::empty(), [2, 0], false);
        window_mut(&mut app).focused = false;
        advance(&mut app, 12.0);
        assert_eq!(app.world().resource::<Mission>().elapsed, 12.0);
        window_mut(&mut app).focused = true;
        tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyL]);
        assert_eq!(app.world().resource::<Mission>().completed, 1);
        assert!(app.world().resource::<Mission>().last_duration.unwrap() >= 12.0);
    }

    #[test]
    fn ecs_staggered_diagonal_is_one_live_move_or_one_recorded_segment() {
        for reduced in [false, true] {
            for recording in [false, true] {
                for (first, second, target) in [
                    (KeyCode::KeyL, KeyCode::KeyK, [3, 3]),
                    (KeyCode::KeyK, KeyCode::KeyL, [3, 3]),
                    (KeyCode::KeyH, KeyCode::KeyJ, [-3, -3]),
                    (KeyCode::KeyJ, KeyCode::KeyH, [-3, -3]),
                ] {
                    let mut app = mission_app(Terrain::empty(), target, reduced);
                    if recording {
                        start_recording(&mut app);
                    }
                    app.world_mut().resource_mut::<Motion>().add_speed(2);
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .press(first);
                    advance(&mut app, 0.0);
                    assert_eq!(app.world().resource::<Motion>().moves(), 0);
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .press(second);
                    advance(&mut app, 0.02);
                    assert_eq!(app.world().resource::<Motion>().moves(), 0);
                    advance(&mut app, 0.03);
                    if recording {
                        assert!(app.world().resource::<Motion>().recording());
                        assert_eq!(app.world().resource::<Motion>().moves(), 0);
                    } else {
                        assert_eq!(app.world().resource::<Motion>().moves(), 1);
                    }
                    assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
                    for key in [first, second, KeyCode::KeyG] {
                        app.world_mut()
                            .resource_mut::<ButtonInput<KeyCode>>()
                            .release(key);
                    }
                    advance(&mut app, 0.0);
                    if recording {
                        finish_recording(&mut app);
                    }
                    advance(&mut app, motion::STEP_SECONDS);
                    assert_eq!(app.world().resource::<Motion>().cell, target);
                    assert_eq!(app.world().resource::<Motion>().moves(), 1);
                    assert_eq!(app.world().resource::<Mission>().completed, 1);
                }
            }
        }
    }

    #[test]
    fn ecs_second_g_press_flushes_a_chord_before_its_window_expires() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [1, 1], reduced);
            for key in [KeyCode::KeyG, KeyCode::KeyL] {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
            }
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyK);
            advance(&mut app, 0.02);
            finish_recording(&mut app);
            assert!(!app.world().resource::<Motion>().recording());
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            advance(&mut app, motion::STEP_SECONDS);
            assert_eq!(app.world().resource::<Motion>().cell, [1, 1]);
            assert_eq!(app.world().resource::<Mission>().completed, 1);
        }
    }

    #[test]
    fn ecs_stop_toggle_preserves_an_expired_chord_and_a_new_final_tap() {
        let mut app = mission_app(Terrain::empty(), [1, 1], false);
        for key in [KeyCode::KeyG, KeyCode::KeyL] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        advance(&mut app, 0.0);
        for key in [KeyCode::KeyG, KeyCode::KeyL] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyK);
            keys.press(KeyCode::KeyG); // Second press, on the final tap update.
        }
        advance(&mut app, 0.06);
        assert!(!app.world().resource::<Motion>().recording());
        // Input after the closing edge must not sneak into the last chord.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyH);
        advance(&mut app, 0.0);
        assert!(!app.world().resource::<Motion>().recording());
        for _ in 0..3 {
            advance(&mut app, motion::STEP_SECONDS);
        }
        assert_eq!(app.world().resource::<Motion>().cell, [1, 1]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        assert_eq!(app.world().resource::<Mission>().completed, 1);
    }

    #[test]
    fn ecs_focus_loss_cancels_an_uncommitted_chord_without_moving() {
        let mut app = input_app();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.0);
        window_mut(&mut app).focused = false;
        advance(&mut app, 0.01);
        window_mut(&mut app).focused = true;
        advance(&mut app, 0.1);
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        assert!(!app.world().resource::<DirectionChords>().pending());
    }

    #[test]
    fn ecs_new_chord_does_not_repeat_the_old_axis_while_collecting() {
        let mut app = input_app();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.0);
        advance(&mut app, input::CHORD_SECONDS);
        advance(&mut app, motion::STEP_SECONDS);
        advance(&mut app, 0.13); // Just before the existing held-repeat deadline.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyK);
        advance(&mut app, 0.0);
        advance(&mut app, 0.02);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        advance(&mut app, 0.03);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);
        for key in [KeyCode::KeyL, KeyCode::KeyK] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        advance(&mut app, 0.0);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [2, 1]);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);
    }

    #[test]
    fn ecs_same_update_g_press_release_and_direction_keeps_recording_until_toggled_off() {
        let mut app = mission_app(Terrain::empty(), [1, 0], false);
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::KeyG);
            keys.press(KeyCode::KeyL);
            keys.release(KeyCode::KeyG);
        }
        advance(&mut app, 0.0);
        assert!(app.world().resource::<Motion>().recording());
        assert!(!app.world().resource::<Motion>().replaying());
        finish_recording(&mut app);
        assert!(app.world().resource::<Motion>().replaying());
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
        assert_eq!(app.world().resource::<Mission>().completed, 1);
    }

    #[test]
    fn ecs_toggle_example_records_until_the_second_press_then_counts_once() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [20, 20], reduced);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyG);
            advance(&mut app, 0.0);
            tap(&mut app, &[KeyCode::KeyA]);
            tap(&mut app, &[KeyCode::KeyA]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 3);
            tap(&mut app, &[KeyCode::KeyL]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
            tap(&mut app, &[KeyCode::KeyJ]);
            assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
            finish_recording(&mut app);
            for _ in 0..3 {
                advance(&mut app, motion::STEP_SECONDS);
            }
            assert_eq!(app.world().resource::<Motion>().cell, [3, -1]);
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
        }
    }

    #[test]
    fn ecs_recording_toggle_records_clickable_speed_and_direction_tiles() {
        let mut app = input_app();
        let size = Vec2::new(960.0, 640.0);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyG);
        advance(&mut app, 0.0);
        for p in [
            speed_key_position(1, size),
            key_position(Direction::Left, size),
        ] {
            window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            advance(&mut app, 0.0);
        }
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
        finish_recording(&mut app);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [-4, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 1);
    }

    #[test]
    fn ecs_only_the_batch_endpoint_can_complete_a_mission() {
        for reduced in [false, true] {
            // Crossing a target or ending an intermediate segment there is not
            // enough: the complete batch must finish at that exact coordinate.
            for target in [[2, 0], [3, 0], [3, -1]] {
                let mut app = mission_app(Terrain::empty(), target, reduced);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(KeyCode::KeyG);
                advance(&mut app, 0.0);
                tap(&mut app, &[KeyCode::KeyA]);
                tap(&mut app, &[KeyCode::KeyA]);
                tap(&mut app, &[KeyCode::KeyL]);
                tap(&mut app, &[KeyCode::KeyJ]);
                assert_eq!(app.world().resource::<Mission>().completed, 0);
                finish_recording(&mut app);
                // The first segment has landed in reduced motion already.
                assert_eq!(app.world().resource::<Mission>().completed, 0);
                assert_eq!(app.world().resource::<Mission>().target, target);
                for _ in 0..3 {
                    advance(&mut app, motion::STEP_SECONDS);
                }
                assert_eq!(app.world().resource::<Motion>().cell, [3, -1]);
                assert_eq!(app.world().resource::<Motion>().moves(), 1);
                let mission = app.world().resource::<Mission>();
                if target == [3, -1] {
                    assert_eq!(mission.completed, 1);
                    assert_ne!(mission.target, target);
                } else {
                    assert_eq!(mission.completed, 0);
                    assert_eq!(mission.target, target);
                }
            }
        }
    }

    #[test]
    fn ecs_speed_tiles_charge_once_per_click_without_moving() {
        for (index, (_, amount)) in SPEED_KEYS.into_iter().enumerate() {
            let mut app = input_app();
            let size = Vec2::new(960.0, 640.0);
            let p = speed_key_position(index, size);
            window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            advance(&mut app, 0.0);
            advance(&mut app, 0.1);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1 + amount);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
        }
    }

    #[test]
    fn ecs_speed_keys_add_their_amount_once_per_press() {
        for (key, increment) in [(KeyCode::KeyA, 1), (KeyCode::KeyS, 3), (KeyCode::KeyD, 5)] {
            let mut app = input_app();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            advance(&mut app, 0.0);
            assert_eq!(
                app.world().resource::<Motion>().cycle_repeats(),
                1 + increment
            );
            for _ in 0..30 {
                advance(&mut app, 0.01);
            }
            assert_eq!(
                app.world().resource::<Motion>().cycle_repeats(),
                1 + increment
            );
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            advance(&mut app, 0.0);
            assert_eq!(
                app.world().resource::<Motion>().cycle_repeats(),
                1 + increment * 2
            );
        }
    }

    #[test]
    fn counter_displays_only_the_number_without_a_name() {
        for value in [1, 10, 301, MAX_COUNTER] {
            let label = counter_label(value);
            assert_eq!(label.parse::<u32>(), Ok(value));
            assert!(label.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn counter_box_fits_all_digits_and_keeps_the_small_keycap_height() {
        for value in [1, 9, 10, 301, MAX_COUNTER] {
            let bounds = counter_box_size();
            assert_eq!(bounds.y, 26.0 * 0.75);
            assert!(bounds.x >= bounds.y);
            assert!(bounds.x >= counter_label(value).len() as f32 * 7.25 + 12.0);
        }
    }

    #[test]
    fn ecs_simultaneous_speed_keys_accumulate_above_nine() {
        let mut app = input_app();
        for key in [KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 10);
        assert_eq!(
            counter_label(app.world().resource::<Motion>().cycle_repeats()),
            "10"
        );
    }

    #[test]
    fn ecs_charging_caps_at_999_and_movement_still_checks_every_obstacle() {
        for reduced in [false, true] {
            for wall in [false, true] {
                let expected = if wall { 899 } else { 999 };
                let terrain = if wall {
                    Terrain::blocks([[900, 0]])
                } else {
                    Terrain::empty()
                };
                let mut app = mission_app(terrain, [expected, 0], reduced);
                app.world_mut().resource_mut::<Motion>().add_speed(995);
                tap(&mut app, &[KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD]);
                assert_eq!(
                    app.world().resource::<Motion>().cycle_repeats(),
                    MAX_COUNTER
                );
                tap(&mut app, &[KeyCode::KeyD]);
                assert_eq!(
                    app.world().resource::<Motion>().cycle_repeats(),
                    MAX_COUNTER
                );
                assert_eq!(app.world().resource::<Motion>().moves(), 0);
                tap(&mut app, &[KeyCode::KeyL]);
                finish_active_travel(&mut app);
                let motion = app.world().resource::<Motion>();
                assert_eq!(motion.cell, [expected, 0]);
                assert_eq!(motion.cycle_repeats(), 1);
                assert_eq!(motion.moves(), 1);
                assert_eq!(app.world().resource::<Mission>().completed, 1);
            }
        }
    }

    #[test]
    fn ecs_charging_above_255_uses_the_full_distance_for_an_exact_landing() {
        for reduced in [false, true] {
            let mut app = mission_app(Terrain::empty(), [301, 0], reduced);
            for _ in 0..60 {
                tap(&mut app, &[KeyCode::KeyD]);
            }
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 301);
            assert_eq!(app.world().resource::<Motion>().moves(), 0);
            tap(&mut app, &[KeyCode::KeyL]);
            finish_active_travel(&mut app);
            assert_eq!(app.world().resource::<Motion>().cell, [301, 0]);
            assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            assert_eq!(app.world().resource::<Mission>().completed, 1);
        }
    }

    #[test]
    fn ecs_speed_and_movement_in_same_update_boost_only_the_next_move() {
        let mut app = input_app();
        for key in [KeyCode::KeyS, KeyCode::KeyL] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
        }
        advance(&mut app, 0.0);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 4);
        advance(&mut app, input::CHORD_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
        for key in [KeyCode::KeyS, KeyCode::KeyL] {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
        }
        advance(&mut app, 0.14);
        assert_eq!(app.world().resource::<Motion>().cell, [4, 0]);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyK);
        advance(&mut app, 0.0);
        advance(&mut app, input::CHORD_SECONDS);
        advance(&mut app, 0.14);
        assert_eq!(app.world().resource::<Motion>().cell, [4, 1]);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
    }

    #[test]
    fn ecs_speed_combines_with_pointer_movement() {
        let mut app = input_app();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyD);
        let p = key_position(Direction::Left, Vec2::new(960.0, 640.0));
        window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        advance(&mut app, 0.14);
        assert_eq!(app.world().resource::<Motion>().cell, [-6, 0]);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
    }

    #[test]
    fn ecs_speed_keys_are_ignored_when_unfocused() {
        let mut app = input_app();
        window_mut(&mut app).focused = false;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyS);
        advance(&mut app, 0.01);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyS);
        window_mut(&mut app).focused = true;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        advance(&mut app, 0.01);
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 2);
    }

    #[test]
    fn ecs_keyboard_combines_all_sixteen_held_key_sets() {
        for mask in 0..16 {
            let down: [bool; 4] = std::array::from_fn(|i| mask & (1 << i) != 0);
            let expected = [
                i64::from(down[3]) - i64::from(down[0]),
                i64::from(down[2]) - i64::from(down[1]),
            ];
            let mut app = input_app();
            for (i, key) in KEY_CODES.into_iter().enumerate().rev() {
                if down[i] {
                    app.world_mut()
                        .resource_mut::<ButtonInput<KeyCode>>()
                        .press(key);
                }
            }
            advance(&mut app, 0.0);
            advance(&mut app, input::CHORD_SECONDS);
            advance(&mut app, 0.14);
            assert_eq!(
                app.world().resource::<Motion>().cell,
                expected,
                "key mask {mask}"
            );
            for key in KEY_CODES {
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(key);
            }
            advance(&mut app, 0.2);
            assert!(!app.world().resource::<Motion>().moving());
        }
    }

    #[test]
    fn ecs_keyboard_and_pointer_share_axis_combination_without_double_counting() {
        for (pointer, expected) in [
            (Direction::Up, [-1, 1]),
            (Direction::Right, [0, 0]),
            (Direction::Left, [-1, 0]),
        ] {
            let mut app = input_app();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyH);
            let p = key_position(pointer, Vec2::new(960.0, 640.0));
            window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            advance(&mut app, 0.0);
            advance(&mut app, input::CHORD_SECONDS);
            advance(&mut app, 0.14);
            assert_eq!(app.world().resource::<Motion>().cell, expected);
        }
    }

    #[test]
    fn coordinates_start_at_zero_and_track_signed_cells() {
        assert_eq!(coordinates([0, 0]), "0:0");
        for (direction, expected) in [
            (Direction::Left, "-1:0"),
            (Direction::Down, "0:-1"),
            (Direction::Up, "0:1"),
            (Direction::Right, "1:0"),
        ] {
            let mut app = input_app();
            let key = KEY_CODES[direction.index()];
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(key);
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            advance(&mut app, 0.0);
            advance(&mut app, 0.14);
            assert_eq!(coordinates(app.world().resource::<Motion>().cell), expected);
        }
        assert_eq!(coordinates([-1234, 5678]), "-1234:5678");
    }

    #[test]
    fn ecs_keyboard_adapter_preserves_all_four_vim_directions() {
        for d in Direction::ALL {
            let mut app = input_app();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KEY_CODES[d.index()]);
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KEY_CODES[d.index()]);
            advance(&mut app, 0.0);
            advance(&mut app, 0.14);
            assert_eq!(
                app.world().resource::<Motion>().cell,
                [d.delta().x as i64, d.delta().y as i64]
            );
        }
    }

    #[test]
    fn ecs_pointer_capture_releases_outside_the_window() {
        let mut app = input_app();
        let size = Vec2::new(960.0, 640.0);
        let p = key_position(Direction::Right, size);
        window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.0);
        assert_eq!(
            app.world().resource::<Pointer>().captured,
            Some(Direction::Right)
        );
        window_mut(&mut app).set_cursor_position(None);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.14);
        advance(&mut app, 0.2);
        assert_eq!(app.world().resource::<Pointer>().captured, None);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [1, 0]);
        assert!(!motion.moving());
    }

    #[test]
    fn ecs_focus_loss_finishes_travel_silently_without_held_repeats() {
        let mut app = mission_app(Terrain::empty(), [-1, 0], false);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyH);
        advance(&mut app, 0.0);
        advance(&mut app, 0.05);
        window_mut(&mut app).focused = false;
        advance(&mut app, 0.01);
        assert!(app.world().resource::<Motion>().moving());
        advance(&mut app, motion::STEP_SECONDS);
        assert!(!app.world().resource::<Arrival>().0);
        assert_eq!(app.world().resource::<Motion>().cell, [-1, 0]);
        assert_eq!(app.world().resource::<Mission>().completed, 1);
        window_mut(&mut app).focused = true;
        advance(&mut app, 0.01);
        advance(&mut app, 0.2);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [-1, 0]);
        assert!(!motion.moving());
    }

    #[test]
    fn ecs_fresh_keyboard_press_on_focus_restore_is_not_lost() {
        let mut app = input_app();
        window_mut(&mut app).focused = false;
        advance(&mut app, 0.01);
        window_mut(&mut app).focused = true;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyH);
        advance(&mut app, 0.01);
        assert!(app.world().resource::<DirectionChords>().pending());
        advance(&mut app, input::CHORD_SECONDS);
        assert!(app.world().resource::<Motion>().moving());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyH);
        advance(&mut app, 0.14);
        assert_eq!(app.world().resource::<Motion>().cell, [-1, 0]);
    }

    #[test]
    fn ecs_click_to_focus_starts_the_clicked_direction() {
        let mut app = input_app();
        window_mut(&mut app).focused = false;
        advance(&mut app, 0.01);
        let p = key_position(Direction::Down, Vec2::new(960.0, 640.0));
        window_mut(&mut app).focused = true;
        window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.01);
        assert_eq!(
            app.world().resource::<Pointer>().captured,
            Some(Direction::Down)
        );
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        advance(&mut app, 0.14);
        assert_eq!(app.world().resource::<Motion>().cell, [0, -1]);
    }

    #[test]
    fn ecs_tab_is_edge_triggered_and_preserves_recording_and_pending_chords() {
        let mut app = input_app();
        start_recording(&mut app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.01);
        assert!(app.world().resource::<DirectionChords>().pending());
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Tab);
        advance(&mut app, 0.01);
        assert!(app.world().resource::<Preferences>().controls_hidden);
        assert!(app.world().resource::<DirectionChords>().pending());
        assert!(app.world().resource::<Motion>().recording());
        advance(&mut app, 0.06); // Holding Tab must not toggle repeatedly.
        assert!(app.world().resource::<Preferences>().controls_hidden);
        assert_eq!(
            app.world().resource::<Motion>().hold_label(),
            "g / recorded 1"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Tab);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyM, KeyCode::Equal]);
        let prefs = app.world().resource::<Preferences>();
        assert!(prefs.muted && prefs.controls_hidden);
        assert_eq!(prefs.minimap_size, 1);
        tap(&mut app, &[KeyCode::Tab]);
        assert!(!app.world().resource::<Preferences>().controls_hidden);
        assert!(app.world().resource::<Motion>().recording());
        finish_recording(&mut app);
        advance(&mut app, motion::STEP_SECONDS);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        window_mut(&mut app).focused = false;
        tap(&mut app, &[KeyCode::Tab]);
        assert!(!app.world().resource::<Preferences>().controls_hidden);
    }

    #[test]
    fn ecs_tab_label_hides_controls_and_invisible_mouse_targets_do_nothing() {
        let mut app = input_app();
        let size = Vec2::new(960.0, 640.0);
        let positions = [
            scene::controls_position(size) + Vec2::X * 60.0,
            key_position(Direction::Right, size),
            speed_key_position(0, size),
            scene::sound_position(size) + Vec2::X * 60.0,
            scene::controls_position(size) + Vec2::X * 60.0,
        ];
        for p in positions {
            window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            advance(&mut app, 0.0);
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            advance(&mut app, 0.2);
            assert!(app.world().resource::<Preferences>().controls_hidden);
            assert_eq!(app.world().resource::<Pointer>().captured, None);
        }
        let prefs = app.world().resource::<Preferences>();
        assert!(!prefs.muted && !prefs.motion.reduced());
        assert_eq!(app.world().resource::<Motion>().cycle_repeats(), 1);
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        tap(&mut app, &[KeyCode::KeyL]); // Keyboard movement remains available.
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        tap(&mut app, &[KeyCode::Tab]);
        assert!(!app.world().resource::<Preferences>().controls_hidden);
    }

    #[test]
    fn ecs_footer_labels_are_clickable() {
        let mut app = input_app();
        let size = Vec2::new(960.0, 640.0);
        let p = scene::sound_position(size) + Vec2::X * 60.0;
        window_mut(&mut app).set_cursor_position(Some(Vec2::new(p.x + 480.0, 320.0 - p.y)));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        advance(&mut app, 0.0);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .release(MouseButton::Left);
        advance(&mut app, 0.0);
        let prefs = app.world().resource::<Preferences>();
        assert!(prefs.muted);
    }

    #[test]
    fn pressing_r_leaves_pending_recorded_directions_unchanged() {
        let mut app = input_app();
        start_recording(&mut app);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyL);
        advance(&mut app, 0.0);
        assert!(app.world().resource::<DirectionChords>().pending());

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        advance(&mut app, 0.0);
        assert!(app.world().resource::<DirectionChords>().pending());
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(KeyCode::KeyR);
        keys.release(KeyCode::KeyL);
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyK]);
        finish_recording(&mut app);

        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.last_move_text(), Some("glkg"));
        assert_eq!(motion.position_cell(), [0, 0]);
        assert!(motion.moving());
    }

    #[test]
    fn ecs_no_motion_batch_teleports_at_the_stop_toggle_and_ignores_intermediate_targets() {
        let mut app = mission_app(Terrain::empty(), [1, 0], false);
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        start_recording(&mut app);
        for key in [KeyCode::KeyL, KeyCode::KeyK, KeyCode::KeyH] {
            tap(&mut app, &[key]);
        }
        assert_eq!(app.world().resource::<Motion>().cell, [0, 0]);
        finish_recording(&mut app);
        let motion = app.world().resource::<Motion>();
        assert_eq!(motion.cell, [0, 1]);
        assert_eq!(motion.moves(), 1);
        assert!(!motion.moving() && !motion.replaying());
        assert_eq!(app.world().resource::<Mission>().completed, 0);
        assert!(app.world().resource::<Arrival>().0);
        start_recording(&mut app);
        for key in [KeyCode::KeyL, KeyCode::KeyJ] {
            tap(&mut app, &[key]);
        }
        finish_recording(&mut app);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        assert_eq!(app.world().resource::<Mission>().completed, 1);
    }

    #[test]
    fn ecs_no_motion_batch_crossing_the_hub_does_not_return_until_a_final_exact_landing() {
        let mut app = mode_app(Mode::Journey);
        app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
        advance(&mut app, 0.0);
        tap(&mut app, &[KeyCode::KeyS]);
        tap(&mut app, &[KeyCode::KeyL]); // Four cells away from the hub.
        start_recording(&mut app);
        tap(&mut app, &[KeyCode::KeyS]);
        tap(&mut app, &[KeyCode::KeyH]); // Intermediate endpoint is the hub.
        tap(&mut app, &[KeyCode::KeyL]);
        finish_recording(&mut app);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Journey);
        assert_eq!(app.world().resource::<Motion>().cell, [1, 0]);
        assert_eq!(app.world().resource::<Motion>().moves(), 2);
        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(app.world().resource::<Game>().mode, Mode::Hub);
        assert_eq!(app.world().resource::<Motion>().moves(), 0);
    }

    #[test]
    fn ecs_no_motion_levels_use_only_the_final_endpoint_for_budget_and_completion() {
        for success in [false, true] {
            let mut app = mode_app(Mode::Level(0));
            app.world_mut().resource_mut::<Preferences>().motion = MotionMode::None;
            advance(&mut app, 0.0); // Fresh input after scene focus restoration.
            start_recording(&mut app);
            if success {
                tap(&mut app, &[KeyCode::KeyS]);
            }
            tap(&mut app, &[KeyCode::KeyL]);
            finish_recording(&mut app);
            let game = app.world().resource::<Game>();
            assert!(
                game.notice
                    .starts_with(if success { "Complete" } else { "Move limit" })
            );
            assert_eq!(app.world().resource::<Motion>().moves(), 1);
            assert_eq!(
                app.world().resource::<Motion>().cell,
                [if success { 4 } else { 1 }, 0]
            );
            assert_eq!(
                app.world().resource::<Mission>().completed,
                u64::from(success)
            );
        }
    }

    #[test]
    fn only_an_established_unfaded_tone_can_sleep_until_its_end() {
        let mut voice = Voice {
            age: 0.06,
            fade: None,
        };
        assert_eq!(voice.tail_wait(false), None);
        assert_eq!(voice.tail_wait(true), Some(sound::DURATION - 0.06));
        voice.fade = Some(0.0);
        assert_eq!(voice.tail_wait(true), None);
        voice.fade = None;
        voice.age = sound::DURATION;
        assert_eq!(voice.tail_wait(true), None);
    }

    #[test]
    fn ecs_audio_without_a_device_has_bounded_voices_and_cleanup() {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<Preferences>()
            .init_resource::<map_view::MapState>()
            .init_resource::<Motion>()
            .insert_resource(Arrival(true))
            .insert_resource(SoundBank {
                clips: vec![Handle::default(); 3],
                next: 0,
                since_last: 1.0,
            })
            .add_systems(Update, audio);
        // No AudioPlugin/device: every AudioPlayer remains pending unless our TTL cleans it.
        for _ in 0..300 {
            advance(&mut app, 1.0 / 60.0);
            let mut query = app.world_mut().query::<&Voice>();
            assert!(query.iter(app.world()).count() <= 2);
        }
        app.world_mut().resource_mut::<Preferences>().muted = true;
        advance(&mut app, 0.01);
        advance(&mut app, 0.02);
        let mut query = app.world_mut().query::<&Voice>();
        assert_eq!(query.iter(app.world()).count(), 0);
    }

    #[test]
    fn speed_guidance_stays_in_footer_and_clear_of_direction_keys() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(759.0, 640.0),
            Vec2::new(760.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(960.0, 1080.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let scale = scene::ui_scale(size);
            let speed = counter_left(size);
            let bottom = -size.y * 0.5;
            assert!((speed.x - charging_row_min(size).x).abs() < 0.001);
            assert!(speed.y + 6.0 * scale <= bottom + scene::footer_height(size));
            let center = counter_position(size);
            let half = counter_box_size() * scale * 0.5;
            assert!((center.x - half.x - speed.x).abs() < 0.001);
            assert!(center.y + half.y <= bottom + scene::footer_height(size));
            assert!(center.y - half.y > speed_key_position(0, size).y + 9.75 * scale);
            assert!(center.x + half.x < scene::hold_position(size).x);
            for index in 0..SPEED_KEYS.len() {
                let p = speed_key_position(index, size);
                assert!(p.y - 12.0 * scale >= bottom);
                assert!(p.y + 12.0 * scale <= bottom + scene::footer_height(size));
                let cursor = Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y);
                assert_eq!(hit_at(cursor, size), Some(Hit::Speed(index)));
            }
            let first_key = key_position(Direction::Left, size);
            let speed_right = speed_key_position(2, size).x + 40.0 * scale;
            if scene::compact_footer(size) {
                assert!(first_key.y - 16.0 * scale > speed.y + 6.0 * scale);
            } else {
                assert!(speed_right + 16.0 * scale < first_key.x);
                assert!(
                    key_position(Direction::Right, size).x + 40.0 * scale
                        < scene::hold_position(size).x
                );
            }
            assert!(speed_right < scene::hold_position(size).x);
            let direction_right = hud::directions_slot(size).max.x;
            assert!(direction_right <= size.x * 0.5 - 12.0 * scale);
        }
    }

    #[test]
    fn keycap_hits_match_rendered_layout_and_survive_resizing() {
        for size in [
            Vec2::new(440.0, 320.0),
            Vec2::new(759.0, 640.0),
            Vec2::new(760.0, 640.0),
            Vec2::new(960.0, 640.0),
            Vec2::new(960.0, 1080.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            for d in Direction::ALL {
                let p = key_position(d, size);
                let cursor = Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y);
                assert_eq!(hit_at(cursor, size), Some(Hit::Key(d)));
                let scale = scene::ui_scale(size);
                assert_eq!(
                    hit_at(cursor + Vec2::X * 12.0 * scale, size),
                    Some(Hit::Key(d))
                );
                assert_eq!(hit_at(cursor + Vec2::X * 17.0 * scale, size), None);
            }
            for (position, hit) in [
                (scene::sound_position(size), Hit::Sound),
                (scene::controls_position(size), Hit::Controls),
            ] {
                let p = position + Vec2::X * 60.0 * scene::ui_scale(size);
                let cursor = Vec2::new(p.x + size.x * 0.5, size.y * 0.5 - p.y);
                assert_eq!(hit_at(cursor, size), Some(hit));
            }
            assert_eq!(hit_at(size * 0.5, size), None);
        }
    }
}
