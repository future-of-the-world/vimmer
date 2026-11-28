//! Collect overlapping direction presses before handing them to movement.
//! One bounded pending chord is shared by live movement and G recording.

use crate::motion::Direction;
use bevy::prelude::*;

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

#[derive(Debug)]
struct Chord {
    buttons: [bool; 4],
    elapsed: f32,
}

#[derive(Resource, Debug, Default)]
pub struct DirectionChords {
    admitted: [bool; 4],
    chord: Option<Chord>,
}

impl DirectionChords {
    pub fn clear(&mut self) {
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
            self.clear();
            return Vec::new();
        }
        if dt > 0.25 {
            // A suspension is not permission to execute a stale chord.
            self.clear();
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
