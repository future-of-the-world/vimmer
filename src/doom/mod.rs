//! Paste-only modal plug-in. The canvas's map, camera pose, recording and ink stay in place.
mod play;
mod plot;
mod screen;
#[cfg(test)]
mod tests;

use crate::{
    CanvasSystems, DirectionChords, Game, Mode, Pointer,
    buffer::TextBuffer,
    map_view::{MapScene, MapState},
    minimap::{fullmap, public_player},
    motion::Motion,
};
use bevy::{prelude::*, window::PrimaryWindow};
use neurodoom::{Button, PlayerAction};
use play::Play;
use screen::Screen;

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
    prior_view: MapState,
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
        commands.insert_resource(std::mem::take(&mut self.prior_view));
        commands.remove_resource::<Self>();
    }
}

// Outlives the session only until the exit chord and other held buttons are released.
#[derive(Resource)]
struct OwnsControls;

pub(crate) fn plugin(app: &mut App) {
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
        release_controls
            .before(CanvasSystems::Clipboard)
            .before(open)
            .run_if(resource_exists::<OwnsControls>),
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
}

fn open(
    mut commands: Commands,
    mut buffer: ResMut<TextBuffer>,
    (game, motion): (Res<Game>, Res<Motion>),
    mut map: ResMut<MapState>,
    paper: Single<Entity, With<fullmap::FullmapPaper>>,
    (mut meshes, mut materials): (ResMut<Assets<Mesh>>, ResMut<Assets<ColorMaterial>>),
    (mut chords, mut pointer): (ResMut<DirectionChords>, ResMut<Pointer>),
) {
    buffer.open_doom = false;
    if game.mode != Mode::Palette || game.transitioning() {
        return;
    }
    match Play::new() {
        Ok(play) => {
            let view = map.drawing_view(
                MapScene::Palette {
                    revision: game.revision,
                },
                public_player(&motion),
            );
            let prior_view = std::mem::replace(&mut *map, view);
            let screen = Screen::new(&mut commands, &mut meshes, &mut materials, *paper);
            chords.clear();
            pointer.captured = None;
            #[cfg(target_arch = "wasm32")]
            crate::web_input::clear_web_input();
            commands.insert_resource(OwnsControls);
            commands.insert_resource(Session {
                play,
                screen,
                prior_view,
                paused: false,
            });
        }
        Err(e) => error!("Cannot open Freedoom: {e}"),
    }
}

fn release_controls(
    mut commands: Commands,
    session: Option<Res<Session>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    // Drain DOM paste and context-menu handoffs even though clipboard/map systems are suspended.
    #[cfg(target_arch = "wasm32")]
    crate::web_input::clear_web_input();
    if session.is_none() && keys.get_pressed().len() == 0 && mouse.get_pressed().len() == 0 {
        commands.remove_resource::<OwnsControls>();
    }
}

fn input(keys: &ButtonInput<KeyCode>, mouse: &ButtonInput<MouseButton>) -> PlayerAction {
    use KeyCode::*;
    // In particular, the native paste chord itself isn't a game control.
    if crate::buffer::modified(keys) {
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
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut session: ResMut<Session>,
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
    let escape = keys.just_pressed(KeyCode::Escape);
    if escape && keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        session.close(&mut commands, &mut meshes, &mut materials);
        return;
    }
    if escape {
        session.paused = !session.paused;
        session.play.reset_clock();
        return;
    }
    let restart = keys.just_pressed(KeyCode::KeyR)
        && (session.paused || session.play.dead() || session.play.finished);
    let result = if restart {
        session.paused = false;
        session.play.restart().map(|_| true)
    } else if session.paused || session.play.finished {
        if keys.just_pressed(KeyCode::KeyL) {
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
            error!("Leaving Freedoom: {e}");
            session.close(&mut commands, &mut meshes, &mut materials);
        }
    }
}
