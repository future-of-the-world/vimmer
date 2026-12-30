//! Resolve overlapping direction presses or typed movement groups for live movement and G recording.

use crate::{
    Game, Mode,
    command::{self, Command},
    motion::Direction,
};
use bevy::{
    input::{InputSystems, keyboard::Key},
    prelude::*,
    window::{PrimaryWindow, WindowEvent},
};
use std::collections::VecDeque;

pub const CHORD_SECONDS: f32 = 0.050;

pub(crate) fn gameplay_modified(keys: &ButtonInput<KeyCode>) -> bool {
    crate::buffer::modified(keys)
        || (cfg!(target_arch = "wasm32") && keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]))
}

// On the web, Shift+Tab belongs to focus traversal and Shift+Escape belongs
// to the browser outside Doom. Other Shift combinations keep their bindings.
pub(crate) fn plain_key(keys: &ButtonInput<KeyCode>) -> bool {
    !cfg!(target_arch = "wasm32") || !keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight])
}

// Links use the same physical positions as live controls, including dead keys.
fn link_character(code: KeyCode, logical: &Key) -> Option<char> {
    Some(match code {
        KeyCode::Semicolon => ';',
        KeyCode::Quote => '\'',
        KeyCode::KeyA => 'a',
        KeyCode::KeyS => 's',
        KeyCode::KeyD => 'd',
        KeyCode::KeyF => 'f',
        KeyCode::KeyG => 'g',
        KeyCode::KeyH => 'h',
        KeyCode::KeyJ => 'j',
        KeyCode::KeyK => 'k',
        KeyCode::KeyL => 'l',
        KeyCode::Space => ' ',
        // Reject invalid printable input without interpreting a translated command.
        _ if matches!(logical, Key::Character(_)) => char::REPLACEMENT_CHARACTER,
        _ => return None,
    })
}

#[derive(Debug, Default)]
pub(crate) struct TypedDirections {
    links: vimmer_script::LinkState,
    group: String,
    pub(crate) preview_delta: [i64; 2],
    moves: VecDeque<Command>,
    pub(crate) frame: TypedFrame,
}

#[derive(Debug, Default)]
pub(crate) struct TypedFrame {
    pub(crate) edited: bool,
    consumed: Vec<KeyCode>,
}

impl TypedFrame {
    pub(crate) fn consumed(&self, key: KeyCode) -> bool {
        self.consumed.contains(&key)
    }
}

impl TypedDirections {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    fn cancel_link(&mut self) {
        self.links = default();
        self.group.clear();
        self.moves.clear();
        self.preview_delta = [0; 2];
    }

    pub(crate) fn capturing(&self) -> bool {
        self.links.active()
    }

    pub(crate) fn counter_label(&self, motion: &crate::motion::Motion) -> String {
        if self.capturing() {
            crate::motion::Motion::format_distance(self.links.distance_halves())
        } else {
            motion.distance_label()
        }
    }

    pub(crate) fn take_move(&mut self) -> Option<Command> {
        self.moves.pop_front()
    }

    pub(crate) fn queued(&self) -> bool {
        !self.moves.is_empty()
    }

    fn press(&mut self, code: KeyCode, character: Option<char>) {
        let link = character == Some(';');
        let interrupt = code == KeyCode::KeyC;
        let consume = link || (self.capturing() && character.is_some() && !interrupt);
        self.frame.consumed.retain(|&key| key != code);
        if consume {
            self.frame.consumed.push(code);
        }
        if interrupt {
            self.cancel_link();
            return;
        }
        let Some(character) = character else { return };
        if !link && !self.capturing() {
            return;
        }
        self.frame.edited = true;
        if self.group.len() + character.len_utf8() > command::MAX_TEXT_BYTES {
            self.cancel_link();
            return;
        }
        self.group.push(character);
        if self.links.feed(character) && !self.capturing() {
            if self.moves.len() < 32
                && let Some(mut commands) = command::parse(&self.group)
                && commands.len() == 1
            {
                self.moves.push_back(commands.pop().unwrap());
            }
            self.group.clear();
            self.preview_delta = [0; 2];
        }
    }
}

const SHORTCUT_MODIFIERS: [KeyCode; 6] = [
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
    KeyCode::AltLeft,
    KeyCode::AltRight,
];

pub(crate) fn install_typed_directions(app: &mut App) {
    // Always drain the ordered events, even on frames on which Doom suspends drive.
    let read = read_typed_directions.after(InputSystems);
    #[cfg(any(target_os = "macos", target_arch = "wasm32"))]
    let read = read.after(crate::modifier_input::reconcile_modifiers);
    app.add_systems(PreUpdate, read);
}

fn read_typed_directions(
    mut events: MessageReader<WindowEvent>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<(Entity, &Window), With<PrimaryWindow>>,
    game: Option<Res<Game>>,
    mut chords: ResMut<DirectionChords>,
    mut modifiers: Local<[bool; SHORTCUT_MODIFIERS.len()]>,
    #[cfg(feature = "doom")] doom: Option<Res<crate::doom::OwnsControls>>,
) {
    let (entity, window) = *window;
    let allowed = window.focused
        && game.is_some_and(|game| game.mode == Mode::Canvas && !game.transitioning());
    #[cfg(feature = "doom")]
    let allowed = allowed && doom.is_none();
    let typed = &mut chords.typed;
    #[cfg(target_arch = "wasm32")]
    if crate::web_input::take_input_reset() {
        // Losing the browser tab/window may leave the canvas element focused.
        typed.cancel_link();
    }
    typed.frame = TypedFrame {
        edited: typed.capturing(),
        ..default()
    };
    let mut focused = allowed;
    let mut edited_link = false;
    if !allowed {
        typed.clear();
    }
    for event in events.read() {
        match event {
            WindowEvent::WindowFocused(event) if event.window == entity => {
                focused = allowed && event.focused;
                if !event.focused {
                    // Keep already-consumed edges out of live movement even
                    // if the window regains focus in this same frame.
                    typed.cancel_link();
                    *modifiers = [false; SHORTCUT_MODIFIERS.len()];
                }
            }
            WindowEvent::KeyboardInput(event) if event.window == entity => {
                if let Some(i) = SHORTCUT_MODIFIERS
                    .iter()
                    .position(|&key| key == event.key_code)
                {
                    modifiers[i] = event.state.is_pressed();
                } else if focused
                    && event.state.is_pressed()
                    && !event.repeat
                    && !modifiers.iter().any(|&down| down)
                {
                    let character = link_character(event.key_code, &event.logical_key);
                    typed.press(event.key_code, character);
                    edited_link |= typed.capturing() && character.is_some();
                }
            }
            _ => {}
        }
    }
    // Parse at most once per input frame, not on every repaint. A pending
    // modifier or empty nested link leaves the last destination in place.
    if cfg!(feature = "ghost")
        && edited_link
        && let Some(delta) = typed.links.preview_delta(&typed.group)
    {
        typed.preview_delta = delta;
    }
    *modifiers = SHORTCUT_MODIFIERS.map(|key| keys.pressed(key));
}

#[derive(Debug)]
struct Chord {
    buttons: [bool; 4],
    elapsed: f32,
}

#[derive(Resource, Debug, Default)]
pub struct DirectionChords {
    admitted: [bool; 4],
    chord: Option<Chord>,
    pub(crate) typed: TypedDirections,
}

impl DirectionChords {
    pub(crate) fn ghost_active(&self, canvas: bool, motion: &crate::motion::Motion) -> bool {
        cfg!(feature = "ghost") && canvas && (self.typed.capturing() || motion.recording())
    }

    pub(crate) fn canvas_ghost(
        &self,
        game: &Game,
        motion: &crate::motion::Motion,
    ) -> Option<crate::world::Position> {
        self.ghost_active(game.mode == Mode::Canvas, motion)
            .then(|| motion.preview_position(self.typed.preview_delta))
    }

    pub fn clear(&mut self) {
        self.clear_chord();
        self.typed.clear();
    }

    pub(crate) fn clear_chord(&mut self) {
        self.admitted = [false; 4];
        self.chord = None;
    }

    pub fn pending(&self) -> bool {
        self.chord.is_some()
    }

    /// Emit at most one group per update. Releasing all directions commits a
    /// short tap early; non-overlapping taps are never merged into a diagonal.
    /// Flush on the G stop toggle before playback, without losing a final tap.
    pub fn resolve(
        &mut self,
        dt: f32,
        presses: &[Direction],
        down: [bool; 4],
        focused: bool,
        flush: bool,
    ) -> Vec<Direction> {
        if !focused {
            self.clear_chord();
            return Vec::new();
        }
        if dt > 0.25 {
            // A suspension is not permission to execute a stale chord.
            self.clear_chord();
        }
        for (admitted, down) in self.admitted.iter_mut().zip(down) {
            *admitted &= down;
        }
        let mut ready = None;
        if let Some(chord) = &mut self.chord {
            chord.elapsed += dt.clamp(0.0, 0.25);
            let overlap = chord
                .buttons
                .iter()
                .zip(down)
                .any(|(&key, down)| key && down);
            if chord.elapsed + f32::EPSILON >= CHORD_SECONDS || !overlap {
                ready = self.chord.take().map(|chord| chord.buttons);
            }
        }
        if !presses.is_empty() {
            let chord = self.chord.get_or_insert(Chord {
                buttons: self.admitted,
                elapsed: 0.0,
            });
            for &direction in presses {
                chord.buttons[direction.index()] = true;
                self.admitted[direction.index()] = down[direction.index()];
            }
        }
        if ready.is_none() && (flush || !self.admitted.iter().any(|&key| key)) {
            ready = self.chord.take().map(|chord| chord.buttons);
        }
        // If an old chord expired alongside a new tap, keep the new tap for
        // the next update rather than combining two distinct commands.
        ready.map_or_else(Vec::new, |mut buttons| {
            // Opposites cancel while both are held. If one was released during
            // collection, let the remaining held direction resume normally.
            for [a, b] in [
                [Direction::Left.index(), Direction::Right.index()],
                [Direction::Down.index(), Direction::Up.index()],
            ] {
                if buttons[a] && buttons[b] && self.admitted[a] != self.admitted[b] {
                    buttons[a] = self.admitted[a];
                    buttons[b] = self.admitted[b];
                }
            }
            Direction::ALL
                .into_iter()
                .filter(|d| buttons[d.index()])
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONE: [bool; 4] = [false; 4];
    const RIGHT: [bool; 4] = [false, false, false, true];
    const UP_RIGHT: [bool; 4] = [false, false, true, true];

    #[test]
    fn staggered_overlapping_keys_form_one_chord_without_a_cardinal_prefix() {
        let mut input = DirectionChords::default();
        assert!(
            input
                .resolve(0.0, &[Direction::Right], RIGHT, true, false)
                .is_empty()
        );
        assert!(
            input
                .resolve(0.02, &[Direction::Up], UP_RIGHT, true, false)
                .is_empty()
        );
        assert_eq!(
            input.resolve(0.03, &[], UP_RIGHT, true, false),
            [Direction::Up, Direction::Right]
        );
        assert!(!input.pending());
        assert!(input.resolve(0.1, &[], UP_RIGHT, true, false).is_empty());
    }

    #[test]
    fn single_held_key_waits_fifty_milliseconds_but_a_short_tap_commits_on_release() {
        let mut input = DirectionChords::default();
        assert!(
            input
                .resolve(0.0, &[Direction::Right], RIGHT, true, false)
                .is_empty()
        );
        assert!(input.resolve(0.049, &[], RIGHT, true, false).is_empty());
        assert_eq!(
            input.resolve(0.001, &[], RIGHT, true, false),
            [Direction::Right]
        );
        input.clear();
        assert!(
            input
                .resolve(0.0, &[Direction::Right], RIGHT, true, false)
                .is_empty()
        );
        assert_eq!(
            input.resolve(0.01, &[], NONE, true, false),
            [Direction::Right]
        );
    }

    #[test]
    fn sequential_non_overlapping_taps_remain_separate_even_within_the_window() {
        let mut input = DirectionChords::default();
        input.resolve(0.0, &[Direction::Right], RIGHT, true, false);
        let up = [false, false, true, false];
        assert_eq!(
            input.resolve(0.01, &[Direction::Up], up, true, false),
            [Direction::Right]
        );
        assert_eq!(input.resolve(0.01, &[], NONE, true, false), [Direction::Up]);
    }

    #[test]
    fn presses_after_the_window_start_a_new_chord_and_flush_keeps_both_commands() {
        let mut input = DirectionChords::default();
        input.resolve(0.0, &[Direction::Right], RIGHT, true, false);
        assert_eq!(
            input.resolve(0.06, &[Direction::Up], NONE, true, true),
            [Direction::Right]
        );
        assert!(input.pending());
        assert_eq!(input.resolve(0.0, &[], NONE, true, true), [Direction::Up]);
        assert!(!input.pending());
    }

    #[test]
    fn same_update_taps_and_opposite_pairs_are_forwarded_without_loss() {
        let mut input = DirectionChords::default();
        assert_eq!(
            input.resolve(0.0, &[Direction::Up, Direction::Right], NONE, true, false),
            [Direction::Up, Direction::Right]
        );
        assert_eq!(
            input.resolve(0.0, &[Direction::Left, Direction::Right], NONE, true, false),
            [Direction::Left, Direction::Right]
        );
    }

    #[test]
    fn releasing_an_opposite_before_commit_resolves_the_remaining_held_axis() {
        let mut input = DirectionChords::default();
        let both = [true, false, false, true];
        assert!(
            input
                .resolve(0.0, &[Direction::Left, Direction::Right], both, true, false)
                .is_empty()
        );
        assert_eq!(
            input.resolve(CHORD_SECONDS, &[], RIGHT, true, false),
            [Direction::Right]
        );
    }

    #[test]
    fn releasing_one_diagonal_key_early_does_not_lose_the_collected_chord() {
        let mut input = DirectionChords::default();
        input.resolve(0.0, &[Direction::Right], RIGHT, true, false);
        input.resolve(0.02, &[Direction::Up], UP_RIGHT, true, false);
        let up = [false, false, true, false];
        assert_eq!(
            input.resolve(0.03, &[], up, true, false),
            [Direction::Up, Direction::Right]
        );
    }

    #[test]
    fn focus_loss_and_stalls_discard_pending_input_without_reviving_old_holds() {
        let mut input = DirectionChords::default();
        input.resolve(0.0, &[Direction::Right], RIGHT, true, false);
        assert!(input.resolve(0.01, &[], RIGHT, false, false).is_empty());
        assert!(input.resolve(0.1, &[], RIGHT, true, false).is_empty());
        input.resolve(0.0, &[Direction::Right], RIGHT, true, false);
        assert!(input.resolve(1.0, &[], RIGHT, true, false).is_empty());
        assert_eq!(
            input.resolve(1.0, &[Direction::Up], NONE, true, false),
            [Direction::Up]
        );
    }
}
