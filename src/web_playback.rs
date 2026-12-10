//! Account for hidden-tab time without feeding large deltas into live input.
use crate::{
    Game,
    buffer::TextBuffer,
    level::Levels,
    mission::Mission,
    motion::{Motion, MotionMode},
};
use bevy::prelude::*;

#[cfg(test)]
const LONG_SCRIPT: usize = 256;

#[derive(Default)]
struct PlaybackClock {
    hidden: bool,
    crossed_hidden: bool,
    active: bool,
    credit: f64,
    work: Option<Motion>,
}

impl PlaybackClock {
    fn visibility(&mut self, visible: bool) {
        self.crossed_hidden |= self.hidden || !visible;
        self.hidden = !visible;
    }

    fn sample(&mut self, dt: f32, eligible: bool, previous_rate: u8) -> bool {
        let away = std::mem::take(&mut self.crossed_hidden) || self.hidden;
        if self.active && eligible && (away || self.credit > 0.0 || self.work.is_some()) {
            // Charge each interval between updates once, including intervals that
            // end with a browser callback while still hidden. The interval
            // used the rate selected before this frame.
            self.credit += f64::from(dt) * f64::from(previous_rate);
            return self.credit > 0.0 || self.work.is_some();
        }
        self.arm(false);
        false
    }

    fn arm(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.credit = 0.0;
            self.work = None;
        }
    }

    fn eligible(&self, buffer: &TextBuffer, motion: &Motion) -> bool {
        buffer.playing(self.work.as_ref().unwrap_or(motion))
    }

    fn take_finish_work(&mut self) -> Option<Motion> {
        // The buffer has already consumed the commands represented by the
        // private catch-up pose. Hand it over instead of starting from the canvas.
        let work = self.work.take();
        self.arm(false);
        work
    }

    fn advance_game(
        &mut self,
        game: &mut Game,
        levels: &Levels,
        mission: &mut Mission,
        buffer: &mut TextBuffer,
        motion: &mut Motion,
        frame: PlaybackFrame,
    ) -> bool {
        // Process each move boundary in order, before dispatching another
        // instruction that could pass a portal, target, or move limit.
        let mut changed = false;
        let remaining = self.advance(buffer, motion, frame, |seconds, work| {
            changed = game.tick(seconds, levels, work, mission);
            changed || game.transitioning()
        });
        if remaining > 0.0 {
            if game.transitioning() {
                changed |= game.tick(remaining, levels, motion, mission);
            } else if game.mode.has_mission() {
                // No more movement to consume this interval. Don't process the
                // last landing twice just to advance the clock.
                mission.advance_clock(remaining);
            }
        }
        changed
    }

    fn advance(
        &mut self,
        buffer: &mut TextBuffer,
        motion: &mut Motion,
        frame: PlaybackFrame,
        mut after_slice: impl FnMut(f64, &mut Motion) -> bool,
    ) -> f64 {
        // Hidden callbacks need no snapshot. Once visible, finish the seek on
        // a private pose/ink state so even a seek that yields never fast-forwards
        // in front of the user. Publish the state at the wall-clock position.
        if !self.hidden && self.work.is_none() {
            self.work = Some(motion.clone());
        }
        let work = self.work.as_mut().unwrap_or(&mut *motion);
        work.set_camera_bias(frame.bias);
        let mut stopped = false;
        // Admit only the script and mute arrivals. Keep the normal integrator
        // for exact landings and ink, with bounded work per browser frame.
        buffer.advance_playback(
            work,
            &mut self.credit,
            false,
            frame.mode,
            frame.viewport,
            |seconds, motion| {
                stopped = after_slice(seconds, motion);
                stopped
            },
        );
        if !stopped {
            work.focused = frame.focused;
        }
        let playing = buffer.playing(work);
        if !playing {
            buffer.reset_playback_rate();
        }
        let done = stopped || !playing || (self.credit == 0.0 && work.moving());
        if !stopped {
            motion.focused = frame.focused;
        }
        if done {
            if let Some(work) = self.work.take() {
                *motion = work;
            }
            return std::mem::take(&mut self.credit);
        }
        0.0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PlaybackFrame {
    pub mode: MotionMode,
    pub viewport: Vec2,
    pub bias: Vec2,
    pub focused: bool,
}

#[cfg(all(target_arch = "wasm32", feature = "doom"))]
pub(crate) use browser::pause;
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{
    arm, elapsed_delta, finish_frame, frame_delta, prepare, take_finish_work, take_mobile_speedups,
    tick,
};

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use crate::{Mode, Preferences, buffer::PLAYBACK_RATES};
    use bevy::platform::time::Instant;
    use js_sys::Function;
    use std::cell::{Cell, RefCell};
    use wasm_bindgen::{JsValue, prelude::wasm_bindgen};

    const MAX_RATE: u8 = PLAYBACK_RATES[PLAYBACK_RATES.len() - 1];

    #[derive(Default)]
    struct MobileSpeed {
        observer: Option<Function>,
        rate: u8, // Zero means no active playback.
        requests: u8,
    }

    thread_local! {
        static CLOCK: RefCell<PlaybackClock> = RefCell::new(PlaybackClock::default());
        // Sample real time once; new input must not inherit a parked interval,
        // but an already playing audio voice still ages while we sleep.
        static FRAME: Cell<(Option<Instant>, f32, bool)> = const { Cell::new((None, 0.0, false)) };
        static SEEK: Cell<Option<PlaybackFrame>> = const { Cell::new(None) };
        static MOBILE_SPEED: RefCell<MobileSpeed> = RefCell::new(MobileSpeed::default());
    }

    pub(crate) fn tick(
        settings: Res<bevy::winit::WinitSettings>,
        prefs: Res<Preferences>,
        mut motion: ResMut<Motion>,
    ) {
        // Bevy's real clock can use the previous render's timestamp and deliver
        // the long delta a frame after visibility returns. Sample the update
        // clock instead, for both ordinary motion and catch-up.
        SEEK.set(None);
        let now = Instant::now();
        let (previous, ..) = FRAME.get();
        let elapsed = previous.map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        let parked = settings.focused_mode != bevy::winit::UpdateMode::Continuous;
        if parked && !prefs.motion.reduced() {
            motion.idle_elapsed(elapsed);
        }
        FRAME.set((Some(now), elapsed, parked));
    }

    pub(crate) fn elapsed_delta() -> f32 {
        FRAME.get().1
    }

    pub(crate) fn frame_delta() -> f32 {
        let (_, elapsed, parked) = FRAME.get();
        if parked { 0.0 } else { elapsed }
    }

    #[wasm_bindgen]
    pub fn set_playback_visibility(visible: bool) {
        CLOCK.with_borrow_mut(|clock| clock.visibility(visible));
    }

    #[wasm_bindgen]
    pub fn observe_mobile_playback_speed(observer: Function) {
        MOBILE_SPEED.with_borrow_mut(|speed| speed.observer = Some(observer));
    }

    #[wasm_bindgen]
    pub fn speed_up_mobile_playback() {
        let queued = MOBILE_SPEED.with_borrow_mut(|speed| {
            if !(1..MAX_RATE).contains(&speed.rate) {
                return false;
            }
            speed.requests = speed
                .requests
                .saturating_add(1)
                .min(PLAYBACK_RATES.len() as u8 - 1);
            true
        });
        if queued {
            crate::web_pacing::wake();
        }
    }

    pub(crate) fn take_mobile_speedups() -> u8 {
        MOBILE_SPEED.with_borrow_mut(|speed| std::mem::take(&mut speed.requests))
    }

    fn publish_mobile_speed(rate: u8) {
        let observer = MOBILE_SPEED.with_borrow_mut(|speed| {
            if speed.rate == rate {
                return None;
            }
            speed.rate = rate;
            if rate == 0 {
                speed.requests = 0;
            }
            speed.observer.clone()
        });
        if let Some(observer) = observer {
            let _ = observer.call2(
                &JsValue::UNDEFINED,
                &JsValue::from(rate),
                &JsValue::from((1..MAX_RATE).contains(&rate)),
            );
        }
    }

    #[cfg(feature = "doom")]
    pub(crate) fn pause() {
        CLOCK.with_borrow_mut(|clock| clock.arm(false));
    }

    pub(crate) fn take_finish_work() -> Option<Motion> {
        CLOCK.with_borrow_mut(PlaybackClock::take_finish_work)
    }

    pub(crate) fn arm(
        game: Res<Game>,
        prefs: Res<Preferences>,
        buffer: Res<TextBuffer>,
        motion: Res<Motion>,
    ) {
        let active = CLOCK.with_borrow_mut(|clock| {
            let active = prefs.motion != MotionMode::None
                && !buffer.finishing()
                && !game.transitioning()
                && clock.eligible(&buffer, &motion);
            // An explicit game action can preempt a prepared seek.
            let preempted = SEEK.take().is_some();
            clock.arm(active && !preempted);
            active
        });
        if prefs.mobile_viewer {
            publish_mobile_speed(if active && game.mode == Mode::Canvas {
                buffer.playback_rate()
            } else {
                0
            });
        }
    }

    pub(crate) fn prepare(
        buffer: &TextBuffer,
        motion: &Motion,
        can_play: bool,
        previous_rate: u8,
        frame: PlaybackFrame,
    ) -> bool {
        CLOCK.with_borrow_mut(|clock| {
            let eligible =
                can_play && frame.mode != MotionMode::None && clock.eligible(buffer, motion);
            let seek = clock.sample(frame_delta(), eligible, previous_rate);
            SEEK.set(seek.then_some(frame));
            seek
        })
    }

    pub(crate) fn finish_frame(
        game: &mut Game,
        levels: &Levels,
        mission: &mut Mission,
        buffer: &mut TextBuffer,
        motion: &mut Motion,
    ) -> Option<bool> {
        let frame = SEEK.take()?;
        Some(CLOCK.with_borrow_mut(|clock| {
            clock.advance_game(game, levels, mission, buffer, motion, frame)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command::CommandInput, motion::Direction, world::Terrain};

    const VIEW: Vec2 = Vec2::new(800.0, 600.0);
    const FRAME: PlaybackFrame = PlaybackFrame {
        mode: MotionMode::Full,
        viewport: VIEW,
        bias: Vec2::ZERO,
        focused: true,
    };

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

        fn frame(&mut self, dt: f32) -> bool {
            let caught_up = self.clock.sample(
                dt,
                self.clock.eligible(&self.buffer, &self.motion),
                self.buffer.playback_rate(),
            );
            if caught_up {
                self.clock
                    .advance(&mut self.buffer, &mut self.motion, FRAME, |_, _| false);
            } else {
                self.buffer
                    .advance(&mut self.motion, dt, true, MotionMode::Full, VIEW);
            }
            self.clock
                .arm(self.clock.eligible(&self.buffer, &self.motion));
            caught_up
        }
    }

    #[test]
    fn hidden_callbacks_dont_double_count_and_fractional_travel_resumes() {
        let mut normal = Playback::new("llllllll");
        let mut throttled = Playback::new("llllllll");
        for state in [&mut normal, &mut throttled] {
            assert!(!state.frame(0.0));
            state.clock.visibility(false);
        }
        assert!(throttled.frame(0.31));
        assert!(throttled.frame(0.12));
        for state in [&mut normal, &mut throttled] {
            state.clock.visibility(true);
        }
        assert!(normal.frame(0.50));
        assert!(throttled.frame(0.07));
        for state in [&normal, &throttled] {
            assert_eq!(state.motion.cell, [3, 0]);
            let (from, tip) = state.motion.public_travel([0, 0]).unwrap();
            assert_eq!(from, Vec2::new(3.0, 0.0));
            assert!(tip.x > 3.5 && tip.x < 4.0);
            assert_eq!(state.clock.credit, 0.0);
        }
        assert!(!normal.frame(0.07));
        assert_eq!(normal.motion.cell, [4, 0]);
    }

    #[test]
    fn hidden_time_uses_the_selected_playback_rate_and_completion_resets_it() {
        let mut state = Playback::new("llll");
        state.frame(0.0);
        state.buffer.speed_up();
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(0.15));
        assert_eq!(state.motion.cell, [2, 0]);
        assert_eq!(state.buffer.playback_rate(), 2);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(0.15));
        assert_eq!(state.motion.cell, [4, 0]);
        assert_eq!(state.buffer.playback_rate(), 1);
    }

    #[test]
    fn finish_keeps_commands_already_consumed_by_hidden_time_catch_up() {
        let mut state = Playback::new(&"l".repeat(LONG_SCRIPT));
        state.frame(0.0);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(100.0));
        assert_eq!(state.motion.cell, [0, 0], "catch-up is still private");

        state
            .buffer
            .begin_finish(state.clock.take_finish_work().unwrap());
        assert!(!state.clock.active);
        for _ in 0..8 {
            state.buffer.advance_finish(
                &mut state.motion,
                FRAME.mode,
                FRAME.viewport,
                FRAME.bias,
                FRAME.focused,
            );
        }
        assert!(!state.buffer.finishing());
        assert_eq!(state.motion.cell, [LONG_SCRIPT as i64, 0]);
    }

    #[test]
    fn final_script_step_counts_but_idle_time_and_live_moves_do_not() {
        let mut state = Playback::new("l");
        assert!(!state.frame(0.0));
        assert!(!state.buffer.pending());
        assert!(state.motion.script_step());
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(30.0));
        assert!(!state.motion.moving());
        assert_eq!(state.motion.cell, [1, 0]);
        state.clock.visibility(false);
        state.clock.visibility(true);
        state.buffer.paste("ll");
        assert!(!state.frame(30.0));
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
        assert!(!state.buffer.playing(&state.motion));
    }

    #[test]
    fn a_long_move_uses_time_instead_of_snapping_and_unfinished_recording_is_not_replayed() {
        let text = format!("{}l", "d".repeat(200));
        let mut state = Playback::new(&text);
        state.frame(0.0); // First dispatch budget only reads charge commands.
        state.frame(0.0);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(0.6));
        assert!(state.motion.script_step());
        let (from, tip) = state.motion.public_travel([0, 0]).unwrap();
        assert_eq!(from, Vec2::ZERO);
        assert!(tip.x > 0.0 && tip.x < crate::motion::MAX_COUNTER as f32);
        assert!(!state.frame(0.1));
        assert!(state.motion.script_step());

        let mut state = Playback::new("gll");
        state.frame(0.0);
        assert!(state.motion.recording());
        assert!(!state.buffer.playing(&state.motion));
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(
            !state
                .clock
                .sample(15.0, state.buffer.playing(&state.motion), 1)
        );
        assert_eq!(state.motion.moves(), 0);
    }

    #[test]
    fn committed_replay_fills_all_missed_ink_in_the_first_return_frame() {
        let text = format!("ag{}g", "dlfk'hsj".repeat(4));
        let mut ordinary = Playback::new(&text);
        let mut caught_up = Playback::new(&text);
        for state in [&mut ordinary, &mut caught_up] {
            state.frame(0.0);
            assert!(state.motion.replaying());
        }
        caught_up.clock.visibility(false);
        caught_up.clock.visibility(true);
        assert!(caught_up.frame(60.0));
        assert!(!caught_up.motion.replaying());
        assert_eq!(caught_up.clock.credit, 0.0);
        for _ in 0..2000 {
            if ordinary.buffer.playing(&ordinary.motion) {
                ordinary.frame(1.0 / 60.0);
            }
        }
        assert!(!ordinary.buffer.playing(&ordinary.motion));
        assert!(!caught_up.buffer.playing(&caught_up.motion));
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
    fn large_seek_yields_without_revealing_intermediate_ink_or_pose() {
        let text = "l".repeat(LONG_SCRIPT);
        let mut state = Playback::new(&text);
        state.frame(0.0);
        let bounds = [-10, 1000, -10, 10];
        let before = state.motion.ink.segments([0, 0], bounds);
        let travel = state.motion.public_travel([0, 0]);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(17.0));
        assert!(state.clock.credit > 0.0);
        assert_eq!(state.motion.public_travel([0, 0]), travel);
        assert_eq!(state.motion.ink.segments([0, 0], bounds), before);
        assert!(state.frame(0.12));
        assert_eq!(state.motion.cell, [122, 0]);
        let (from, tip) = state.motion.public_travel([0, 0]).unwrap();
        assert_eq!(from, Vec2::new(122.0, 0.0));
        assert!((122.0..123.0).contains(&tip.x));
        assert!(!state.frame(0.01));
    }

    #[test]
    fn interrupt_drops_private_seek_without_publishing_it() {
        let mut state = Playback::new(&"l".repeat(LONG_SCRIPT));
        state.frame(0.0);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.frame(30.0));
        assert!(state.clock.work.is_some());
        assert!(!state.clock.sample(0.01, false, 1));
        state.motion.interrupt();
        state.buffer.clear();
        assert_eq!(state.clock.credit, 0.0);
        assert!(state.clock.work.is_none());
        assert_eq!(state.motion.cell, [0, 0]);
    }

    #[test]
    fn catch_up_checks_the_portal_before_consuming_the_next_instruction() {
        use crate::game::Mode;
        let mut game = Game::new(0);
        let levels = Levels(Vec::new());
        let mut mission = Mission::fixed([0, 0]);
        let mut state = Playback::new("jjll");
        game.enter(Mode::Hub, &levels, &mut state.motion, &mut mission);
        state.frame(0.0);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.clock.sample(1.0, true, 1));
        assert!(state.clock.advance_game(
            &mut game,
            &levels,
            &mut mission,
            &mut state.buffer,
            &mut state.motion,
            FRAME,
        ));
        assert_eq!(game.mode, Mode::Canvas);
        assert_eq!(state.motion.cell, [0, 0]);
        assert!(!state.motion.focused);
        assert!(state.buffer.pending()); // Game::update clears it on scene change.
        assert_eq!(state.clock.credit, 0.0);
    }

    #[test]
    fn catch_up_recognizes_a_level_target_at_the_move_limit() {
        use crate::{game::Mode, level::Level};
        let mut game = Game::new(0);
        let levels = Levels(vec![
            Level::parse(r#"{"id":"line","name":"Line","order":0,"max_moves":2,"map":["S.T."]}"#)
                .unwrap(),
        ]);
        let mut mission = Mission::fixed([0, 0]);
        let mut state = Playback::new("llh");
        game.enter(Mode::Level(0), &levels, &mut state.motion, &mut mission);
        state.frame(0.0);
        state.clock.visibility(false);
        state.clock.visibility(true);
        assert!(state.clock.sample(0.5, true, 1));
        assert!(!state.clock.advance_game(
            &mut game,
            &levels,
            &mut mission,
            &mut state.buffer,
            &mut state.motion,
            FRAME,
        ));
        assert!(game.transitioning());
        assert_eq!(state.motion.cell, [2, 0]);
        assert_eq!(state.motion.moves(), 2);
        assert_eq!(mission.completed, 1);
        assert!((mission.last_duration.unwrap() - 0.28).abs() < 0.000_01);
        assert!(state.buffer.pending());
    }
}
