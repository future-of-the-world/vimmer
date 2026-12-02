//! Paste-only modal plug-in. The canvas's map, camera pose, recording and ink stay in place.
mod audio;
mod music;
mod play;
mod plot;
mod screen;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::set_url as set_web_url;

use crate::{
    CanvasSystems, DirectionChords, Game, Mode, Pointer, Preferences,
    buffer::TextBuffer,
    map_view::{Projection, SheetOverlay},
    minimap::fullmap,
};
use bevy::{input::keyboard::KeyboardInput, prelude::*, window::PrimaryWindow};
use neurodoom::{Button, PlayerAction};
use play::Play;
use screen::Screen;
use std::collections::HashSet;

const LICENSES: &str = concat!(
    "Freedoom: Phase 1, v0.13.0\n",
    include_str!("data/Freedoom-LICENSE"),
    "\nNeuroDoom 0.6.7\n",
    include_str!("data/NeuroDoom-LICENSE")
);

pub(crate) fn is_trigger(text: &str) -> bool {
    text == "doom"
}

#[derive(Resource)]
struct Session {
    play: Play,
    screen: Screen,
    paused: bool,
}

impl Session {
    fn close(
        &mut self,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<ColorMaterial>,
    ) {
        self.screen.close(commands, meshes, materials);
        commands.remove_resource::<SheetOverlay>();
        commands.remove_resource::<Self>();
    }
}

// Keep the canvas suspended through the frame that closes Doom.
#[derive(Resource)]
pub(crate) struct OwnsControls;

#[cfg(target_arch = "wasm32")]
#[derive(Resource)]
struct PendingDownload;

#[derive(Resource, Default)]
struct ExitKeys(HashSet<KeyCode>);

impl ExitKeys {
    fn capture(&mut self, keys: &mut ButtonInput<KeyCode>, mouse: &mut ButtonInput<MouseButton>) {
        self.0.extend(keys.get_pressed().copied());
        keys.reset_all();
        // Mouse buttons don't auto-repeat, so clearing their cached state is enough.
        mouse.reset_all();
    }
}

pub(crate) fn plugin(app: &mut App) {
    audio::install(app);
    app.init_resource::<ExitKeys>();
    app.configure_sets(
        Update,
        CanvasSystems::Clipboard.run_if(not(resource_exists::<OwnsControls>)),
    )
    .configure_sets(
        Update,
        CanvasSystems::Play.run_if(not(resource_exists::<OwnsControls>)),
    )
    .add_systems(
        Update,
        hand_back_controls
            .before(CanvasSystems::Clipboard)
            .before(open),
    )
    .add_systems(
        Update,
        (
            open.run_if(|buffer: Res<TextBuffer>| buffer.open_doom),
            update.run_if(resource_exists::<Session>),
        )
            .chain()
            .after(CanvasSystems::Clipboard)
            .before(CanvasSystems::Play),
    )
    .add_systems(
        Update,
        screen::paint
            .after(update)
            .after(fullmap::paint)
            .run_if(resource_exists::<Session>),
    );
    #[cfg(target_arch = "wasm32")]
    app.add_systems(
        Update,
        poll_download
            .run_if(resource_exists::<PendingDownload>)
            .after(open)
            .before(update),
    );
}

fn open(
    mut commands: Commands,
    mut buffer: ResMut<TextBuffer>,
    game: Res<Game>,
    paper: Single<(Entity, &fullmap::FullmapPaper)>,
    #[cfg(not(target_arch = "wasm32"))] (mut meshes, mut materials): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<ColorMaterial>>,
    ),
    (mut chords, mut pointer): (ResMut<DirectionChords>, ResMut<Pointer>),
) {
    // Consume this paste against the already painted view, before navigation runs.
    buffer.open_doom = false;
    let (_paper_entity, paper) = paper.into_inner();
    if game.mode != Mode::Canvas
        || game.transitioning()
        || !paper.0.is_some_and(Projection::at_widest_canvas_zoom)
    {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let play = match Play::new() {
        Ok(play) => play,
        Err(e) => {
            error!("Cannot open Vimmerdoom: {e}");
            return;
        }
    };
    chords.clear();
    pointer.captured = None;
    commands.insert_resource(OwnsControls);
    #[cfg(not(target_arch = "wasm32"))]
    enter(
        play,
        _paper_entity,
        &mut commands,
        &mut meshes,
        &mut materials,
    );
    #[cfg(target_arch = "wasm32")]
    {
        crate::web_input::clear_web_input();
        crate::web_playback::pause();
        commands.insert_resource(PendingDownload);
        commands.insert_resource(SheetOverlay { label: "doom" });
        start_download();
    }
}

fn enter(
    play: Play,
    paper: Entity,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
) {
    let screen = Screen::new(commands, meshes, materials, paper);
    commands.insert_resource(SheetOverlay { label: "doom" });
    commands.insert_resource(Session {
        play,
        screen,
        paused: false,
    });
}

#[cfg(target_arch = "wasm32")]
fn start_download() {
    match web::start() {
        Ok(()) => web::status(Some("Doom loading · Shift+Esc return")),
        Err(error) => download_failed(error),
    }
}

#[cfg(target_arch = "wasm32")]
fn download_failed(error: impl std::fmt::Display) {
    warn!("Cannot open Vimmerdoom: {error}");
    web::status(Some("Doom unavailable · R retry · Shift+Esc return"));
}

#[cfg(target_arch = "wasm32")]
fn poll_download(
    mut commands: Commands,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut exit_keys: ResMut<ExitKeys>,
    window: Single<&Window, With<PrimaryWindow>>,
    paper: Single<Entity, With<fullmap::FullmapPaper>>,
    (mut meshes, mut materials): (ResMut<Assets<Mesh>>, ResMut<Assets<ColorMaterial>>),
) {
    if !window.focused {
        return;
    }
    if !crate::input::gameplay_modified(&keys)
        && keys.just_pressed(KeyCode::Escape)
        && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
    {
        web::cancel();
        web::status(None);
        exit_keys.capture(&mut keys, &mut mouse);
        commands.remove_resource::<PendingDownload>();
        commands.remove_resource::<SheetOverlay>();
        return;
    }
    if let Some(result) = web::poll() {
        // Release the browser ArrayBuffer before allocating the live engine.
        let wad = result.and_then(web::inflate);
        match wad.map_err(Into::into).and_then(Play::from_wad) {
            Ok(play) => {
                web::status(None);
                commands.remove_resource::<PendingDownload>();
                enter(play, *paper, &mut commands, &mut meshes, &mut materials);
            }
            Err(error) => download_failed(error),
        }
    } else if keys.just_pressed(KeyCode::KeyR) && !web::busy() && crate::input::plain_key(&keys) {
        start_download();
    }
}

fn hand_back_controls(
    mut commands: Commands,
    owns_controls: Option<Res<OwnsControls>>,
    session: Option<Res<Session>>,
    #[cfg(target_arch = "wasm32")] pending: Option<Res<PendingDownload>>,
    mut events: MessageReader<KeyboardInput>,
    mut exit_keys: ResMut<ExitKeys>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
) {
    // Drain DOM handoffs during Doom (including its exit frame), but keep any
    // fresh paste queued for the first canvas frame.
    #[cfg(target_arch = "wasm32")]
    let pending = pending.is_some();
    #[cfg(not(target_arch = "wasm32"))]
    let pending = false;
    #[cfg(target_arch = "wasm32")]
    if session.is_some() || pending {
        crate::web_input::clear_web_input();
    }
    if owns_controls.is_some() && session.is_none() && !pending {
        commands.remove_resource::<OwnsControls>();
    }
    // Bevy treats a repeat after reset as a new press. Suppress repeats of
    // Doom's held keys only; a release or a fresh press returns that key.
    for event in events.read() {
        if !event.repeat && !exit_keys.0.is_empty() {
            exit_keys.0.remove(&event.key_code);
        }
    }
    for &key in &exit_keys.0 {
        if keys.pressed(key) {
            keys.reset(key);
        }
    }
}

fn input(keys: &ButtonInput<KeyCode>, mouse: &ButtonInput<MouseButton>) -> PlayerAction {
    use KeyCode::*;
    // In particular, the native paste chord itself isn't a game control.
    if crate::input::gameplay_modified(keys) {
        return PlayerAction::default();
    }
    let axis = |positive: &[KeyCode], negative: &[KeyCode]| -> i8 {
        i8::from(positive.iter().any(|k| keys.pressed(*k)))
            - i8::from(negative.iter().any(|k| keys.pressed(*k)))
    };
    let speed = if keys.any_pressed([ShiftLeft, ShiftRight]) {
        2
    } else {
        1
    };
    let down = |key| keys.pressed(key) || keys.just_pressed(key);
    let mut action = PlayerAction {
        forward_move: 25 * speed * axis(&[KeyW, ArrowUp], &[KeyS, ArrowDown]),
        side_move: 24 * speed * axis(&[KeyD], &[KeyA]),
        angle_turn: 640 * i16::from(axis(&[ArrowLeft], &[ArrowRight])),
        weapon_select: [
            Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8,
        ]
        .into_iter()
        .position(down)
        .map_or(0, |i| i as u8 + 1),
        ..default()
    };
    if down(Space) || mouse.pressed(MouseButton::Left) || mouse.just_pressed(MouseButton::Left) {
        action.buttons |= Button::Attack;
    }
    if down(KeyE) {
        action.buttons |= Button::Use;
    }
    action
}

fn update(
    mut commands: Commands,
    time: Res<Time<Real>>,
    (mut keys, mut mouse): (
        ResMut<ButtonInput<KeyCode>>,
        ResMut<ButtonInput<MouseButton>>,
    ),
    window: Single<&Window, With<PrimaryWindow>>,
    mut session: ResMut<Session>,
    (mut exit_keys, mut prefs): (ResMut<ExitKeys>, ResMut<Preferences>),
    (mut meshes, mut materials): (ResMut<Assets<Mesh>>, ResMut<Assets<ColorMaterial>>),
) {
    if !window.focused {
        session.paused = true;
        session.play.reset_clock();
        return;
    }
    if session.is_added() {
        return;
    }
    let keyboard = !crate::input::gameplay_modified(&keys);
    let commands_allowed = !cfg!(target_arch = "wasm32") || keyboard;
    let escape = commands_allowed && keys.just_pressed(KeyCode::Escape);
    if escape && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        exit_keys.capture(&mut keys, &mut mouse);
        session.close(&mut commands, &mut meshes, &mut materials);
        return;
    }
    if keyboard && crate::input::plain_key(&keys) && keys.just_pressed(KeyCode::Tab) {
        prefs.controls_hidden = !prefs.controls_hidden;
    }
    if escape {
        session.paused = !session.paused;
        session.play.reset_clock();
        return;
    }
    if keyboard && keys.just_pressed(KeyCode::KeyM) {
        prefs.muted = !prefs.muted;
    }
    let restart = commands_allowed
        && keys.just_pressed(KeyCode::KeyR)
        && (session.paused || session.play.dead() || session.play.finished);
    let result = if restart {
        session.paused = false;
        session.play.restart().map(|_| true)
    } else if session.paused || session.play.finished {
        if commands_allowed && keys.just_pressed(KeyCode::KeyL) {
            info!("{LICENSES}");
        }
        return;
    } else {
        session
            .play
            .advance(time.delta_secs_f64(), input(&keys, &mouse))
    };
    match result {
        Ok(true) => session.screen.dirty = true,
        Ok(false) => (),
        Err(e) => {
            error!("Leaving Vimmerdoom: {e}");
            exit_keys.capture(&mut keys, &mut mouse);
            session.close(&mut commands, &mut meshes, &mut materials);
        }
    }
}
