//! Account for hidden-tab time without feeding large deltas into live input.
use crate::{
    buffer::TextBuffer,
    motion::{Motion, MotionMode},
};
use bevy::prelude::*;

const PALETTE_WORK_PER_FRAME: usize = 8;

#[derive(Default)]
struct PlaybackClock {
    hidden: bool,
    crossed_hidden: bool,
    active: bool,
    credit: f32,
}

impl PlaybackClock {
    fn visibility(&mut self, visible: bool) {
        self.crossed_hidden |= self.hidden || !visible;
        self.hidden = !visible;
    }

    fn sample(&mut self, dt: f32, eligible: bool) -> bool {
        let away = std::mem::take(&mut self.crossed_hidden) || self.hidden;
        if self.active && eligible && (away || self.credit > 0.0) {
            // Charge each interval between updates once, including intervals that
            // end with a browser callback while still hidden.
            self.credit += dt;
            return self.credit > 0.0;
        }
        self.credit = 0.0;
        false
    }

    fn arm(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.credit = 0.0;
        }
    }

    fn advance(
        &mut self,
        buffer: &mut TextBuffer,
        motion: &mut Motion,
        mode: MotionMode,
        viewport: Vec2,
        palette: bool,
    ) {
        // Outside Palette the game must see each landing before the next
        // instruction can make progress (portals, mission targets and limits).
        let budget = if palette { PALETTE_WORK_PER_FRAME } else { 1 };
        for _ in 0..budget {
            if !eligible(buffer, motion) || (self.credit <= 0.0 && motion.moving()) {
                break;
            }
            let dt = motion.catch_up_slice(self.credit);
            // The paste source with focus=false admits only the script, clears
            // held/pending live moves, and produces no arrival sounds.
            buffer.advance(motion, dt, false, mode, viewport);
            self.credit -= dt;
        }
        if !eligible(buffer, motion) {
            self.credit = 0.0;
        }
    }
}

fn eligible(buffer: &TextBuffer, motion: &Motion) -> bool {
    motion.replaying() || motion.script_step() || (!motion.moving() && buffer.pending())
}

#[cfg(all(target_arch = "wasm32", feature = "doom"))]
pub(crate) use browser::pause;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{advance, arm, frame_delta, tick};

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use crate::{Game, Preferences};
    use bevy::platform::time::Instant;
    use std::cell::{Cell, RefCell};
    use wasm_bindgen::prelude::wasm_bindgen;

    thread_local! {
        static CLOCK: RefCell<PlaybackClock> = RefCell::new(PlaybackClock::default());
        static FRAME: Cell<(Option<Instant>, f32)> = const { Cell::new((None, 0.0)) };
    }

    pub(crate) fn tick() {
        // Bevy's real clock can use the previous render's timestamp and deliver
        // the long delta a frame after visibility returns. Sample the update
        // clock instead, for both ordinary motion and catch-up.
        let now = Instant::now();
        let (previous, _) = FRAME.get();
        FRAME.set((
            Some(now),
            previous.map_or(0.0, |last| now.duration_since(last).as_secs_f32()),
        ));
    }

    pub(crate) fn frame_delta() -> f32 {
        FRAME.get().1
    }

    #[wasm_bindgen]
    pub fn set_playback_visibility(visible: bool) {
        CLOCK.with_borrow_mut(|clock| clock.visibility(visible));
    }

    #[cfg(feature = "doom")]
    pub(crate) fn pause() {
        CLOCK.with_borrow_mut(|clock| clock.arm(false));
    }

    pub(crate) fn arm(
        game: Res<Game>,
        prefs: Res<Preferences>,
        buffer: Res<TextBuffer>,
        motion: Res<Motion>,
    ) {
        CLOCK.with_borrow_mut(|clock| {
            clock.arm(
                prefs.motion != MotionMode::None
                    && !game.transitioning()
                    && eligible(&buffer, &motion),
            );
        });
    }

    pub(crate) fn advance(
        buffer: &mut TextBuffer,
        motion: &mut Motion,
        dt: f32,
        can_play: bool,
        mode: MotionMode,
        viewport: Vec2,
        palette: bool,
    ) -> bool {
        CLOCK.with_borrow_mut(|clock| {
            if clock.sample(
                dt,
                can_play && mode != MotionMode::None && eligible(buffer, motion),
            ) {
                clock.advance(buffer, motion, mode, viewport, palette);
                return true;
            }
            false
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command::CommandInput, motion::Direction, world::Terrain};

    const VIEW: Vec2 = Vec2::new(800.0, 600.0);

    struct Playback {
        clock: PlaybackClock,
        buffer: TextBuffer,
        motion: Motion,
    }

    impl Playback {
        fn new(text: &str) -> Self {
            let mut state = Self {
                clock: PlaybackClock::default(),
                buffer: TextBuffer::default(),
                motion: Motion::new(Terrain::empty()),
            };
            state.buffer.paste(text);
            state
        }

        fn frame(&mut self, dt: f32, palette: bool) -> bool {
            let caught_up = self.clock.sample(dt, eligible(&self.buffer, &self.motion));
            if caught_up {
                self.clock.advance(
                    &mut self.buffer,
                    &mut self.motion,
                    MotionMode::Full,
                    VIEW,
                    palette,
                );
            } else {
                self.buffer
                    .advance(&mut self.motion, dt, true, MotionMode::Full, VIEW);
            }
            self.clock.arm(eligible(&self.buffer, &self.motion));
            caught_up
        }
    }

    #[test]
    fn hidden_callbacks_dont_double_count_and_fractional_travel_resumes() {
        let mut normal = Playback::new("llllllll");
        let mut throttled = Playback::new("llllllll");
        for state in [&mut normal, &mut throttled] {
            assert!(!state.frame(0.0, true));
            state.clock.visibility(false);
        }
        assert!(throttled.frame(0.31, true));
        assert!(throttled.frame(0.12, true));
        for state in [&mut normal, &mut throttled] {
            state.clock.visibility(true);
        }
        assert!(normal.frame(0.50, true));
        assert!(throttled.frame(0.07, true));
        for state in [&normal, &throttled] {
            assert_eq!(state.motion.cell, [3, 0]);
            let (from, tip) = state.motion.public_travel([0, 0]).unwrap();
            assert_eq!(from, Vec2::new(3.0, 0.0));
            assert!(tip.x > 3.5 && tip.x < 4.0);
            assert_eq!(state.clock.credit, 0.0);
        }
        assert!(!normal.frame(0.07, true));
        assert_eq!(normal.motion.cell, [4, 0]);
    }

    #[test]
    fn final_script_step_counts_but_idle_time_and_live_moves_do_not() {
        let mut state = Playback::new("l");
        assert!(!state.frame(0.0, true));
        assert!(!state.buffer.pending());
        assert!(state.motion.script_step());
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(30.0, true));
        assert!(!state.motion.moving());
        assert_eq!(state.motion.cell, [1, 0]);
        state.clock.visibility(false);
        state.clock.visibility(true);
        state.buffer.paste("ll");
        assert!(!state.frame(30.0, true));
        assert_eq!(state.motion.cell, [1, 0]);
        state.motion.interrupt();
        state.buffer.clear();
        state.motion.handle_input(
            CommandInput {
                presses: vec![Direction::Right],
                ..default()
            },
            0.0,
            true,
            MotionMode::Full,
            VIEW,
        );
        assert!(!eligible(&state.buffer, &state.motion));
    }

    #[test]
    fn a_long_move_uses_time_instead_of_snapping_and_unfinished_recording_is_not_replayed() {
        let text = format!("{}l", "d".repeat(200));
        let mut state = Playback::new(&text);
        state.frame(0.0, true); // First dispatch budget only reads charge commands.
        state.frame(0.0, true);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(0.6, true));
        assert!(state.motion.script_step());
        let (from, tip) = state.motion.public_travel([0, 0]).unwrap();
        assert_eq!(from, Vec2::ZERO);
        assert!(tip.x > 0.0 && tip.x < crate::motion::MAX_COUNTER as f32);
        assert!(!state.frame(0.1, true));
        assert!(state.motion.script_step());

        let mut state = Playback::new("gll");
        state.frame(0.0, true);
        assert!(state.motion.recording());
        assert!(!eligible(&state.buffer, &state.motion));
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(
            !state
                .clock
                .sample(15.0, eligible(&state.buffer, &state.motion))
        );
        assert_eq!(state.motion.moves(), 0);
    }

    #[test]
    fn committed_replay_matches_foreground_ink_and_catch_up_is_bounded() {
        let text = format!("ddg{}g", "dlfk'hsj".repeat(4));
        let mut ordinary = Playback::new(&text);
        let mut caught_up = Playback::new(&text);
        for state in [&mut ordinary, &mut caught_up] {
            state.frame(0.0, true);
            assert!(state.motion.replaying());
        }
        caught_up.clock.visibility(false);
        caught_up.clock.visibility(true);
        assert!(caught_up.frame(60.0, true));
        assert!(caught_up.motion.replaying());
        assert!(caught_up.clock.credit > 0.0);
        for _ in 0..2000 {
            if eligible(&ordinary.buffer, &ordinary.motion) {
                ordinary.frame(1.0 / 60.0, true);
            }
            if eligible(&caught_up.buffer, &caught_up.motion) {
                caught_up.frame(1.0 / 60.0, true);
            }
        }
        assert!(!eligible(&ordinary.buffer, &ordinary.motion));
        assert!(!eligible(&caught_up.buffer, &caught_up.motion));
        assert_eq!(caught_up.clock.credit, 0.0);
        assert_eq!(
            caught_up.motion.exact_position(),
            ordinary.motion.exact_position()
        );
        assert_eq!(caught_up.motion.moves(), ordinary.motion.moves());
        let bounds = [-200, 200, -200, 200];
        assert_eq!(
            caught_up.motion.ink.segments([0, 0], bounds),
            ordinary.motion.ink.segments([0, 0], bounds)
        );
    }

    #[test]
    fn non_palette_keeps_each_landing_visible_to_game_and_interrupt_drops_credit() {
        let mut state = Playback::new("llll");
        state.frame(0.0, false);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(20.0, false));
        assert_eq!(state.motion.landings(), &[[1, 0]]);
        assert!(state.clock.credit > 0.0);
        assert!(state.frame(0.01, false)); // Dispatch next instruction, don't land yet.
        assert!(state.motion.landings().is_empty());
        assert!(state.frame(0.01, false));
        assert_eq!(state.motion.landings(), &[[2, 0]]);
        assert!(!state.clock.sample(0.01, false)); // C preempts the catch-up branch.
        state.motion.interrupt();
        state.buffer.clear();
        state.clock.arm(false);
        assert_eq!(state.clock.credit, 0.0);
    }
}
