//! Mode selection and fixed-level lifecycle, separate from movement/terrain.

use crate::{
    Arrival, Pointer,
    buffer::TextBuffer,
    input::DirectionChords,
    level::Levels,
    mission::Mission,
    motion::Motion,
    world::{Cell, Terrain},
};
use bevy::{prelude::*, window::PrimaryWindow};

/// Journey's fixed return tile. Levels still rebase S here, but it is not a portal.
pub const HUB_ENTRY: Cell = [0, 0];
pub const JOURNEY_PORTAL: Cell = [-2, 0];
pub const LEVELS_PORTAL: Cell = [2, 0];
pub const CANVAS_PORTAL: Cell = [0, -2];
const TRANSITION_SECONDS: f64 = 0.65;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Hub,
    Journey,
    Canvas,
    Level(usize),
}

impl Mode {
    pub fn has_mission(self) -> bool {
        matches!(self, Self::Journey | Self::Level(_))
    }

    pub fn holds_to_hub(self) -> bool {
        matches!(self, Self::Canvas | Self::Level(_))
    }
}

// Journey remains available internally for its retained code and regression tests,
// but has no player-facing admission path.
pub const PORTALS: [(Mode, Cell, &str); 2] = [
    (Mode::Level(0), LEVELS_PORTAL, "Levels"),
    (Mode::Canvas, CANVAS_PORTAL, "Canvas"),
];

#[derive(Clone, Copy, Debug)]
enum Next {
    Retry,
    Level(usize),
    Hub,
}

#[derive(Debug)]
struct Transition {
    next: Next,
    remaining: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldAction {
    Hub,
    Clear,
}

impl HeldAction {
    pub const ALL: [Self; 2] = [Self::Hub, Self::Clear];

    fn index(self) -> usize {
        match self {
            Self::Hub => 0,
            Self::Clear => 1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Hub => "esc / hold to hub",
            Self::Clear => "del / hold to clear",
        }
    }
}

#[derive(Debug, Default)]
struct ActionHold {
    down: bool,
    elapsed: Option<f64>,
}

impl ActionHold {
    fn advance(&mut self, seconds: f64, down: bool, fresh: bool, allowed: bool) -> bool {
        let was_down = std::mem::replace(&mut self.down, down);
        if !allowed || !seconds.is_finite() || !(0.0..=0.25).contains(&seconds) || !down {
            self.elapsed = None;
            return false;
        }
        if fresh && !was_down {
            self.elapsed = Some(0.0);
        } else if let Some(elapsed) = &mut self.elapsed {
            *elapsed += seconds;
            if *elapsed >= 1.0 {
                self.elapsed = None;
                return true;
            }
        }
        false
    }
}

#[derive(Resource, Debug)]
pub struct Game {
    pub mode: Mode,
    pub revision: u64,
    pub attempt: u64,
    pub notice: String,
    seed: u64,
    canvas_only: bool,
    transition: Option<Transition>,
    action_holds: [ActionHold; 2],
}

impl Game {
    pub fn new(seed: u64) -> Self {
        Self {
            mode: Mode::Hub,
            revision: 0,
            attempt: 1,
            notice: String::new(),
            seed,
            canvas_only: false,
            transition: None,
            action_holds: default(),
        }
    }

    pub fn canvas_only(seed: u64) -> Self {
        Self {
            mode: Mode::Canvas,
            canvas_only: true,
            ..Self::new(seed)
        }
    }

    pub fn can_return_to_hub(&self) -> bool {
        !self.canvas_only && self.mode.holds_to_hub()
    }

    pub fn transitioning(&self) -> bool {
        self.transition.is_some()
    }

    /// Esc in Levels/Canvas and Canvas-only deletion keys need a fresh second.
    /// Conflicting Canvas holds, invalid input and stalls require a new press.
    pub fn hold_actions(
        &mut self,
        seconds: f64,
        down: [bool; 2],
        fresh: [bool; 2],
        allowed: bool,
    ) -> Option<HeldAction> {
        let can_return = self.can_return_to_hub();
        let allowed = allowed && !(can_return && self.mode == Mode::Canvas && down[0] && down[1]);
        let mut completed = None;
        for action in HeldAction::ALL {
            let i = action.index();
            let supported = match action {
                HeldAction::Hub => can_return,
                HeldAction::Clear => self.mode == Mode::Canvas,
            };
            if self.action_holds[i].advance(seconds, down[i], fresh[i], allowed && supported) {
                completed = Some(action);
            }
        }
        completed
    }

    pub fn action_hint(&self, action: HeldAction) -> String {
        if action == HeldAction::Hub && !self.can_return_to_hub() {
            return String::new();
        }
        self.action_holds[action.index()].elapsed.map_or_else(
            || action.label().into(),
            |elapsed| crate::scene::hold_progress_label(action.label(), elapsed * 100.0),
        )
    }

    pub fn action_active(&self, action: HeldAction) -> bool {
        self.action_holds[action.index()].elapsed.is_some()
    }

    pub fn enter(
        &mut self,
        mode: Mode,
        levels: &Levels,
        motion: &mut Motion,
        mission: &mut Mission,
    ) {
        if self.canvas_only && mode != Mode::Canvas {
            return;
        }
        // Ink belongs to this attempt/visit, not the layout. Every entry below
        // resets Motion (including settled ink, partial tips and pending None
        // work); revision invalidates both the world and minimap render caches.
        // Journey mission replacement does not enter a scene, so it keeps ink.
        self.mode = mode;
        self.revision = self.revision.wrapping_add(1);
        self.attempt = 1;
        self.transition = None;
        self.notice.clear();
        // Retain physical latches so entering a scene with a key already held
        // cannot arm an action. Scene entry never restores old canvas ink.
        for hold in &mut self.action_holds {
            hold.elapsed = None;
        }
        match mode {
            Mode::Hub => {
                let floor = (-4..=4).flat_map(|x| (-2..=2).map(move |y| [x, y]));
                motion.reset(Terrain::fixed(floor), None, None);
                *mission = Mission::fixed(JOURNEY_PORTAL);
            }
            Mode::Journey => {
                let terrain = Terrain::new(self.seed);
                *mission = Mission::new(&terrain, [0, 0]);
                motion.reset(terrain, None, None);
            }
            Mode::Canvas => {
                motion.reset_canvas();
                *mission = Mission::fixed(HUB_ENTRY);
            }
            Mode::Level(index) => {
                let level = &levels.0[index];
                motion.reset(
                    level.terrain.clone(),
                    Some(level.max_moves),
                    Some(level.target),
                );
                *mission = Mission::fixed(level.target);
            }
        }
    }

    fn schedule(&mut self, next: Next, notice: String, motion: &mut Motion) {
        for hold in &mut self.action_holds {
            hold.elapsed = None;
        }
        self.notice = notice;
        self.transition = Some(Transition {
            next,
            remaining: TRANSITION_SECONDS,
        });
        motion.cancel_input();
    }

    /// Returns true when the scene changes; callers invalidate input/pointer capture.
    pub fn tick(
        &mut self,
        seconds: f64,
        levels: &Levels,
        motion: &mut Motion,
        mission: &mut Mission,
    ) -> bool {
        if let Some(transition) = &mut self.transition {
            transition.remaining -= seconds;
            if transition.remaining > 0.0 {
                return false;
            }
            let next = transition.next;
            let attempt = self.attempt;
            match next {
                Next::Retry => {
                    self.enter(self.mode, levels, motion, mission);
                    self.attempt = attempt.saturating_add(1);
                }
                Next::Level(index) => self.enter(Mode::Level(index), levels, motion, mission),
                Next::Hub => {
                    self.enter(Mode::Hub, levels, motion, mission);
                    self.notice = "All levels complete - choose a mode".into();
                }
            }
            return true;
        }
        // Landing events already exclude spawn/idle, blocked attempts, and
        // intermediate F segments. Return immediately and clear old input before
        // the hub can admit another move. Levels and Canvas use held Esc;
        // their origin is an ordinary cell, not a return portal.
        if self.mode == Mode::Journey && motion.landings().contains(&HUB_ENTRY) {
            self.enter(Mode::Hub, levels, motion, mission);
            self.notice = "Back at hub - choose a mode".into();
            return true;
        }
        match self.mode {
            Mode::Hub => {
                let selected = motion.landings().iter().find_map(|cell| {
                    PORTALS
                        .iter()
                        .find(|(_, target, _)| target == cell)
                        .map(|(mode, _, _)| *mode)
                });
                if let Some(mode) = selected {
                    self.enter(mode, levels, motion, mission);
                    return true;
                }
            }
            Mode::Journey => mission.update(seconds, motion.landings(), motion.terrain()),
            Mode::Canvas => {}
            Mode::Level(index) => {
                mission.advance_clock(seconds);
                // The final allowed landing wins over a held-repeat attempt
                // occurring at the same boundary. Intermediate batch cells do not.
                if motion.landings().contains(&mission.target) {
                    mission.complete(mission.target);
                    let next = if index + 1 < levels.0.len() {
                        Next::Level(index + 1)
                    } else {
                        Next::Hub
                    };
                    self.schedule(next, format!("Complete - {}", levels.0[index].name), motion);
                } else if motion.limit_exceeded()
                    || (motion.moves() >= levels.0[index].max_moves
                        && (!motion.landings().is_empty()
                            || (!motion.moving() && !motion.recording() && !motion.replaying())))
                {
                    // Final eligible endpoints exhaust the attempt immediately.
                    // Also retry a spent batch interrupted by C once idle;
                    // active playback must not be cut short by the move limit.
                    self.schedule(Next::Retry, "Move limit - restarting".into(), motion);
                }
            }
        }
        false
    }

    pub fn mode_label(&self, levels: &Levels) -> String {
        match self.mode {
            Mode::Hub => "choose mode".into(),
            Mode::Journey => "journey".into(),
            Mode::Canvas => "canvas".into(),
            Mode::Level(index) => format!("levels {}/{}", index + 1, levels.0.len()),
        }
    }

    pub fn status(&self, levels: &Levels, motion: &Motion) -> Option<String> {
        if !self.notice.is_empty() {
            return Some(self.notice.clone());
        }
        match self.mode {
            Mode::Hub => Some("h j k l / land exactly to choose".into()),
            Mode::Journey => None,
            Mode::Canvas => Some(String::new()),
            Mode::Level(index) => Some(format!(
                "moves {}/{}   try {}   {}",
                motion.moves(),
                levels.0[index].max_moves,
                self.attempt,
                levels.0[index].name
            )),
        }
    }
}

#[cfg(test)]
#[path = "game_tests.rs"]
mod tests;

#[allow(clippy::too_many_arguments)]
pub fn update(
    time: Res<Time<Real>>,
    levels: Res<Levels>,
    mut game: ResMut<Game>,
    mut motion: ResMut<Motion>,
    mut mission: ResMut<Mission>,
    mut chords: ResMut<DirectionChords>,
    mut text_buffer: ResMut<TextBuffer>,
    mut pointer: ResMut<Pointer>,
    mut arrival: ResMut<Arrival>,
    capture: Res<crate::Capture>,
    map: Option<Res<crate::map_view::MapState>>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
) {
    let seconds = if capture.smoke {
        1.0 / 60.0
    } else {
        #[cfg(target_arch = "wasm32")]
        {
            f64::from(crate::web_frame_seconds(&time))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            time.delta_secs_f64()
        }
    };
    let allowed = (capture.smoke || window.focused)
        && !crate::input::gameplay_modified(&keys)
        && !keys.just_pressed(KeyCode::KeyC)
        && !game.transitioning();
    // Backspace (Mac Delete) and forward Delete are aliases for one logical
    // clear hold. Overlap cannot double-trigger or rearm it without release.
    let clear_keys = [KeyCode::Backspace, KeyCode::Delete];
    // An Escape used to dismiss the full map cannot also start a hub hold.
    let hub_key =
        crate::input::plain_key(&keys) && !map.is_some_and(|map| map.active || map.just_closed);
    let action = game.hold_actions(
        seconds,
        [
            hub_key && keys.pressed(KeyCode::Escape),
            clear_keys.iter().any(|&key| keys.pressed(key)),
        ],
        [
            hub_key && keys.just_pressed(KeyCode::Escape),
            clear_keys.iter().any(|&key| keys.just_pressed(key)),
        ],
        allowed,
    );
    let changed = match action {
        Some(HeldAction::Hub) => {
            game.enter(Mode::Hub, &levels, &mut motion, &mut mission);
            game.notice = "Back at hub - choose a mode".into();
            true
        }
        Some(HeldAction::Clear) => {
            motion.clear_canvas();
            text_buffer.clear();
            chords.clear();
            pointer.captured = None;
            arrival.0 = false;
            false
        }
        #[cfg(target_arch = "wasm32")]
        None => crate::web_playback::finish_frame(
            &mut game,
            &levels,
            &mut mission,
            &mut text_buffer,
            &mut motion,
        )
        .unwrap_or_else(|| game.tick(seconds, &levels, &mut motion, &mut mission)),
        #[cfg(not(target_arch = "wasm32"))]
        None => game.tick(seconds, &levels, &mut motion, &mut mission),
    };
    if changed || game.transitioning() {
        text_buffer.clear();
    }
    if changed {
        chords.clear();
        pointer.captured = None;
        arrival.0 = false;
    }
}
