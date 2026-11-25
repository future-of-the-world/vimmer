//! Movement owns logical cells and step boundaries; rendering stays near a floating origin.

use crate::{
    command::{write_charge, write_direction},
    ink::Paths,
    world::{Cell, Position, Terrain, offset, relative},
};
use bevy::{math::DVec2, prelude::*};
use num_bigint::BigUint;
use std::{collections::VecDeque, f32::consts::PI};

pub const CELL: f32 = 80.0;
pub const STEP_SECONDS: f32 = 0.140;
pub const MAX_TRAVEL_SECONDS: f32 = 1.4;

/// Ordinary moves stay quick; long boosts use a bounded, distance-aware flight.
/// Use actual obstacle-clipped axis distance, so diagonals and wall slides keep
/// the same cadence as equivalent cardinal travel. Reduced motion keeps this lock.
#[cfg(test)]
pub fn travel_seconds(delta: Cell) -> f32 {
    travel_duration(delta[0].unsigned_abs().max(delta[1].unsigned_abs()) as f32)
}

fn travel_seconds_fractional(halves: Cell) -> f32 {
    travel_duration(halves[0].unsigned_abs().max(halves[1].unsigned_abs()) as f32 * 0.5)
}

fn travel_duration(distance: f32) -> f32 {
    let stretch = ((distance - 9.0).max(0.0) / (MAX_COUNTER - 9) as f32)
        .sqrt()
        .min(1.0);
    STEP_SECONDS + (MAX_TRAVEL_SECONDS - STEP_SECONDS) * stretch
}
const FIRST_REPEAT: f32 = 0.280;
const REPEAT: f32 = 0.200;
const BASE_CHARGE_HALVES: u32 = 2;
const MIN_CHARGE_HALVES: u32 = 1;
pub const MAX_COUNTER: u32 = 999;
const MAX_CHARGE_HALVES: u32 = MAX_COUNTER * 2;
const REBASE_DISTANCE: i64 = 4096;
const MAX_BATCH_MOVES: usize = 1024;
const TELEPORT_STEPS_PER_UPDATE: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionMode {
    #[default]
    Full,
    Reduced,
    None,
}

impl MotionMode {
    pub fn from_reduced(reduced: bool) -> Self {
        if reduced { Self::Reduced } else { Self::Full }
    }

    pub fn reduced(self) -> bool {
        self != Self::Full
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "normal",
            Self::Reduced => "partly",
            Self::None => "none",
        }
    }
}

// Zero means inherit the enclosing operation's mode. Three presses explicitly
// select normal, even inside a partly animated scope.
#[derive(Clone, Copy, Debug, Default)]
struct MotionPrefix(u8);

impl MotionPrefix {
    fn advance(&mut self, presses: u8) {
        for _ in 0..presses {
            self.0 = self.0 % 3 + 1;
        }
    }

    fn mode(self) -> Option<MotionMode> {
        match self.0 {
            1 => Some(MotionMode::Reduced),
            2 => Some(MotionMode::None),
            3 => Some(MotionMode::Full),
            _ => None,
        }
    }

    fn resolve(self, inherited: Option<MotionMode>) -> Option<MotionMode> {
        if inherited == Some(MotionMode::None) {
            inherited
        } else {
            self.mode().or(inherited)
        }
    }

    fn write_text(self, text: &mut String) {
        for _ in 0..self.0 {
            text.push('r');
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct RecordedMove {
    direction: Vec2,
    halves: u32,
    motion: MotionPrefix,
}

impl RecordedMove {
    fn write_text(self, text: &mut String) {
        self.motion.write_text(text);
        write_charge(text, self.halves.div_ceil(2));
        if !self.halves.is_multiple_of(2) {
            text.push('f');
        }
        write_direction(text, self.direction);
    }
}

#[derive(Clone, Copy, Debug)]
enum RecordedAction {
    Move(RecordedMove),
    TogglePen,
    Open {
        times: u32,
        end: usize,
        motion: MotionPrefix,
    },
    Close {
        start: usize,
    },
}

#[derive(Clone, Copy, Debug)]
struct PreparedMove {
    movement: RecordedMove,
    mode: Option<MotionMode>,
    atomic_scope: Option<u64>,
    draw: bool,
    // Pen transitions scanned at this start, still private until admission.
    stamps: [bool; 2],
}

enum Scan {
    Move(PreparedMove),
    End,
    Yield,
}

// Per-open body parity, including the repeated effects of nested cycles.
fn cycle_parities(queue: &VecDeque<RecordedAction>) -> Vec<bool> {
    let mut result = vec![false; queue.len()];
    let mut stack = Vec::new();
    let mut parity = false;
    for action in queue {
        match *action {
            RecordedAction::TogglePen => parity = !parity,
            RecordedAction::Open { .. } => {
                stack.push(parity);
                parity = false;
            }
            RecordedAction::Close { start } => {
                result[start] = parity;
                let RecordedAction::Open { times, .. } = queue[start] else {
                    unreachable!()
                };
                parity = stack.pop().expect("closed program") ^ (parity && times % 2 == 1);
            }
            RecordedAction::Move(_) => {}
        }
    }
    result
}

#[derive(Clone, Debug)]
struct Teleport {
    work: Box<Motion>,
    // None denotes a whole G operation. A cycle owns one ID across its repeats.
    scope: Option<u64>,
    arrived: bool,
}

#[derive(Clone, Debug)]
struct ReplayCycle {
    start: usize,
    remaining: u32,
    moved: bool,
    mode: Option<MotionMode>,
    atomic_scope: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct CycleInput {
    root: bool,
    start: bool,
    end: bool,
    toggle_pen: bool,
    motion_presses: u8,
    prior: Vec<Direction>,
}

#[derive(Clone, Debug, Default)]
struct Batch {
    // A bounded program, not an expanded queue: nested repeat counts never multiply memory.
    queue: VecDeque<RecordedAction>,
    authored: usize,
    // A repeated root occupies the first cycle slot; a one-pass root is implicit.
    repeated_root: bool,
    // Instruction index and preview at entry; closing never rescans the tape.
    open_cycles: Vec<(usize, bool)>,
    motion: MotionPrefix,
    next_scope: u64,
    // End-of-cycle pen effects belong to the cycle even when lookahead
    // has already advanced across its boundary to find the next movement.
    atomic_tail: Option<(bool, [bool; 2])>,
    deferred_collisions: bool,
    cycle_input: CycleInput,
    pc: usize,
    replay_cycles: Vec<ReplayCycle>,
    // Prepared moves and scan/terminal pen remain speculative until admission/end.
    next_move: Option<PreparedMove>,
    entry_pen: bool,
    preview_pen: bool,
    scan_pen: bool,
    scan_stamps: [bool; 2],
    scan_end: bool,
    cycle_parities: Vec<bool>,
    // Expanded move counts within each action's enclosing cycle, never expanded commands.
    move_suffixes: Vec<BigUint>,
    recording: bool,
    replaying: bool,
    counted: bool,
    cursor: Position,
    hold_down: bool,
    hold_pressed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Left, Self::Down, Self::Up, Self::Right];

    pub const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Down => 1,
            Self::Up => 2,
            Self::Right => 3,
        }
    }

    pub fn delta(self) -> Vec2 {
        match self {
            Self::Left => Vec2::NEG_X,
            Self::Down => Vec2::NEG_Y,
            Self::Up => Vec2::Y,
            Self::Right => Vec2::X,
        }
    }
}

/// Resolve axes from the whole button set, never from input event order.
fn axes(buttons: [bool; 4]) -> Vec2 {
    Vec2::new(
        (i8::from(buttons[Direction::Right.index()]) - i8::from(buttons[Direction::Left.index()]))
            as f32,
        (i8::from(buttons[Direction::Up.index()]) - i8::from(buttons[Direction::Down.index()]))
            as f32,
    )
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    delta: Vec2,
    held: bool,
}

#[derive(Clone, Debug)]
struct Step {
    direction: Vec2,
    delta: Cell,
    from: Position,
    halves: Cell,
    elapsed: f32,
    duration: f32,
    camera_from: Vec2,
    // Relative to the destination cell, never a huge GPU-space coordinate.
    camera_end: Vec2,
    draw: bool,
    scripted_motion: bool,
    snapped: bool,
    sounded: bool,
    mission_landing: bool,
}

impl Step {
    fn travel(&self) -> f32 {
        if self.snapped {
            1.0
        } else {
            smoothstep(self.elapsed / self.duration)
        }
    }

    fn nearest_path_position(&self, interval_halves: i64) -> Position {
        let progress = f64::from(self.travel()) / interval_halves as f64;
        // Round displacement from the start so ties go forward in all directions
        // and both axes of a diagonal stay on the same path.
        self.from.advance(
            self.halves
                .map(|axis| (axis as f64 * progress).round() as i64 * interval_halves),
        )
    }

    fn interruption_halves(&self) -> Cell {
        let progress = f64::from(self.travel());
        self.halves
            .map(|axis| axis.signum() * (axis.unsigned_abs() as f64 * progress).ceil() as i64)
    }

    fn endpoint(&self) -> Position {
        self.from.advance(self.halves)
    }

    fn pixels(&self) -> DVec2 {
        pixel_delta(self.halves) * 0.5
    }
}

#[derive(Resource, Clone, Debug)]
pub struct Motion {
    pub cell: Cell,
    half_cell: [u8; 2],
    terrain: Terrain,
    pub ink: Paths,
    landings: Vec<Cell>,
    moves: u64,
    last_move: String,
    move_limit: Option<u64>,
    limit_exceeded: bool,
    stop_at: Option<Cell>,
    charge_halves: u32,
    counter_pending: bool,
    motion_prefix: MotionPrefix,
    instant_presentation: bool,
    pen_down: bool,
    work_left: usize,
    batch: Batch,
    // None-mode replay runs on a private copy. Its intermediate cells and ink
    // are never exposed to rendering, missions or move-budget lifecycle checks.
    teleport: Option<Teleport>,
    camera: Vec2,
    camera_bias: Vec2,
    step: Option<Step>,
    pending: Option<Pending>,
    held: [bool; 4],
    repeat_left: f32,
    pub focused: bool,
    blink_wait: f32,
    blink_elapsed: Option<f32>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            cell: [0, 0],
            half_cell: [0; 2],
            terrain: Terrain::empty(),
            ink: Paths::default(),
            landings: Vec::with_capacity(2),
            moves: 0,
            last_move: String::new(),
            move_limit: None,
            limit_exceeded: false,
            stop_at: None,
            charge_halves: BASE_CHARGE_HALVES,
            counter_pending: false,
            motion_prefix: MotionPrefix::default(),
            instant_presentation: false,
            pen_down: true,
            work_left: TELEPORT_STEPS_PER_UPDATE,
            batch: Batch::default(),
            teleport: None,
            camera: Vec2::new(0.0, 30.0),
            camera_bias: Vec2::ZERO,
            step: None,
            pending: None,
            held: [false; 4],
            repeat_left: FIRST_REPEAT,
            focused: true,
            blink_wait: 8.0,
            blink_elapsed: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub origin: Cell,
    pub ground: Vec2,
    pub camera: Vec2,
    pub face: Vec2,
    pub eye_height: f32,
}

fn smoothstep(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

fn contained_camera(camera: Vec2, destination: Vec2, viewport: Vec2) -> Vec2 {
    let half_zone = viewport.max(Vec2::splat(16.0)) * 0.25;
    camera
        + (destination - camera - half_zone).max(Vec2::ZERO)
        + (destination - camera + half_zone).min(Vec2::ZERO)
}

fn pixel_delta(delta: Cell) -> DVec2 {
    DVec2::new(delta[0] as f64, delta[1] as f64) * f64::from(CELL)
}

/// Calculate the destination's small camera offset without losing integer cells
/// or screen-space margins when a boost exceeds f32's exact integer range.
fn destination_camera(camera: Vec2, delta: Cell, bias: Vec2, viewport: Vec2) -> Vec2 {
    let camera = camera.as_dvec2() - pixel_delta(delta);
    let destination = -bias.as_dvec2();
    let half = viewport.max(Vec2::splat(16.0)).as_dvec2() * 0.25;
    (camera
        + (destination - camera - half).max(DVec2::ZERO)
        + (destination - camera + half).min(DVec2::ZERO))
    .as_vec2()
}

impl Motion {
    pub fn new(terrain: Terrain) -> Self {
        Self {
            terrain,
            ..default()
        }
    }

    /// New scene/attempt: discard motion, charging, batches and old held state.
    pub fn reset(&mut self, terrain: Terrain, limit: Option<u64>, target: Option<Cell>) {
        *self = Self {
            last_move: std::mem::take(&mut self.last_move),
            move_limit: limit,
            stop_at: target,
            focused: false,
            ..Self::new(terrain)
        };
    }

    pub fn cancel_input(&mut self) {
        if self.batch.recording {
            self.motion_prefix = MotionPrefix::default();
        }
        self.teleport = None;
        self.batch = Batch::default();
        self.pending = None;
        self.held = [false; 4];
        self.repeat_left = FIRST_REPEAT;
    }

    /// Stop at the first half-cell boundary at or ahead of the visible position.
    /// Preserve the camera without sounding or promoting intermediate batch legs.
    pub fn interrupt(&mut self) {
        // Discard private calculation and stop any previously visible step.
        self.teleport = None;
        self.landings.clear();
        let pose = self.pose(false);
        if let Some(step) = self.step.take() {
            let halves = step.interruption_halves();
            let position = step.from.advance(halves);
            if step.draw {
                self.ink.record_exact(step.from, halves, 1.0);
            }
            let moved = position != step.from;
            self.cell = position.cell;
            self.half_cell = position.half;
            // Rebase the current view instead of finishing the planned camera trip.
            self.camera = pose.camera + relative(pose.origin, self.cell) * CELL;
            if moved
                && !step.snapped
                && step.mission_landing
                && let Some(cell) = position.whole_cell()
            {
                self.landings.push(cell);
            }
        }
        self.cancel_input();
    }

    /// Stop just like C, then erase public ink (including the spawn dot).
    /// Interruption discards private None work and active tips first, so no
    /// previously admitted path can republish erased ink after clearing.
    pub fn clear_ink(&mut self) {
        self.interrupt();
        self.landings.clear();
        self.ink.clear();
    }

    pub fn limit_exceeded(&self) -> bool {
        self.limit_exceeded
    }

    fn count_move(&mut self) -> bool {
        if self.move_limit.is_some_and(|limit| self.moves >= limit) {
            self.limit_exceeded = true;
            return false;
        }
        self.moves = self.moves.saturating_add(1);
        true
    }

    pub fn terrain(&self) -> &Terrain {
        &self.terrain
    }

    pub fn set_camera_bias(&mut self, bias: Vec2) {
        self.camera_bias = bias;
        if let Some(Teleport { work, .. }) = &mut self.teleport {
            work.camera_bias = bias;
        }
    }

    /// Mission-eligible endpoints: live moves and final batch segments only.
    pub fn landings(&self) -> &[Cell] {
        &self.landings
    }

    /// Last settled exact position, before any active animated step.
    pub fn position(&self) -> Position {
        Position {
            cell: self.cell,
            half: self.half_cell,
        }
    }

    pub fn exact_position(&self) -> Position {
        if let Some(step) = &self.step
            && step.snapped
        {
            step.endpoint()
        } else {
            self.position()
        }
    }

    pub fn position_cell(&self) -> Cell {
        self.exact_position().cell
    }

    pub fn step_seconds(&self) -> f32 {
        self.step
            .as_ref()
            .map_or(STEP_SECONDS, |step| step.duration)
    }

    #[cfg(test)]
    pub fn remaining_seconds(&self) -> f32 {
        self.step
            .as_ref()
            .map_or(0.0, |step| (step.duration - step.elapsed).max(0.0))
    }

    /// Presentation-only nearest cell; this never emits a landing or spends a move.
    pub fn nearest_cell(&self) -> Cell {
        self.step.as_ref().map_or(self.cell, |step| {
            // Use whole-cell sampling for paths with whole endpoints.
            let interval_halves =
                if step.from.whole_cell().is_some() && step.endpoint().whole_cell().is_some() {
                    2
                } else {
                    1
                };
            step.nearest_path_position(interval_halves).cell
        })
    }

    /// Growing ink centerline, in cell units relative to a nearby render origin.
    /// Read actual checked travel, not requested directions or queued commands.
    pub fn trace_tip(&self, origin: Cell) -> Option<(Vec2, Vec2)> {
        self.step.as_ref().filter(|step| step.draw)?;
        self.public_travel(origin)
    }

    /// Public travel is independent of whether this movement draws ink.
    pub fn public_travel(&self, origin: Cell) -> Option<(Vec2, Vec2)> {
        self.step.as_ref().map(|step| {
            let from = relative(self.cell, origin) + step.from.fraction();
            let delta = Vec2::new(step.halves[0] as f32, step.halves[1] as f32) * 0.5;
            (from, from + delta * step.travel())
        })
    }

    pub fn moving(&self) -> bool {
        self.step.is_some()
    }

    /// Session total: one per actual live move or nonempty replayed batch.
    /// Only the final batch segment reports a mission landing.
    pub fn moves(&self) -> u64 {
        self.moves
    }

    /// Canonical text for the last admitted move, not a history of raw key edges.
    /// Preserve it across scene resets so a level attempt can be copied/retried.
    pub fn last_move_text(&self) -> Option<&str> {
        (!self.last_move.is_empty()).then_some(self.last_move.as_str())
    }

    /// Cycle counts are whole. Round a fractional charge up to retain at
    /// least one repetition and make the count recoverable from the HUD.
    pub fn cycle_repeats(&self) -> u32 {
        self.charge_halves.div_ceil(2)
    }

    #[cfg(test)]
    pub fn has_fractional_distance(&self) -> bool {
        !self.charge_halves.is_multiple_of(2)
    }

    pub fn subtract_half(&mut self) {
        self.counter_pending = true;
        self.charge_halves = self.charge_halves.saturating_sub(1).max(MIN_CHARGE_HALVES);
        if let Some(Teleport { work, .. }) = &mut self.teleport {
            work.subtract_half();
        }
    }

    pub fn pen_down(&self) -> bool {
        self.pen_down
    }

    pub fn pen_state_label(&self) -> &'static str {
        let down = if self.recording() {
            self.batch.preview_pen
        } else {
            self.pen_down()
        };
        if down { "; / ink on" } else { "; / ink off" }
    }

    fn stamp_tail(&mut self) {
        let fraction = self
            .public_travel(self.cell)
            .map_or_else(|| self.position().fraction(), |(_, end)| end);
        self.ink.dot(self.cell, fraction);
    }

    fn rebase_pen(&mut self) {
        self.rebase_future_pen();
        if self.pen_down {
            self.stamp_tail();
            // A live stamp is public even while None is computing privately.
            // Carry that same public point into the eventual atomic commit.
            let fraction = self
                .public_travel(self.cell)
                .map_or_else(|| self.position().fraction(), |(_, end)| end);
            if let Some(Teleport { work, .. }) = &mut self.teleport {
                work.ink.dot(self.cell, fraction);
            }
        }
    }

    fn rebase_future_pen(&mut self) {
        self.pen_down = !self.pen_down;
        self.batch.scan_pen = !self.batch.scan_pen;
        self.batch.scan_stamps.swap(0, 1);
        if let Some((down, stamps)) = &mut self.batch.atomic_tail {
            *down = !*down;
            stamps.swap(0, 1);
        }
        if let Some(next) = &mut self.batch.next_move {
            next.draw = !next.draw;
            next.stamps.swap(0, 1);
        }
        if let Some(Teleport { work, .. }) = &mut self.teleport {
            work.rebase_future_pen();
        }
    }

    fn execute_pen_toggle(&mut self) {
        if self.batch.recording {
            if self.batch.authored < MAX_BATCH_MOVES {
                self.batch.queue.push_back(RecordedAction::TogglePen);
                self.batch.authored += 1;
                self.batch.preview_pen = !self.batch.preview_pen;
            }
        } else {
            self.rebase_pen();
            if !self.replaying() {
                self.last_move = ";".into();
            }
        }
    }

    pub fn distance_label(&self) -> String {
        let whole = self.charge_halves / 2;
        if self.charge_halves.is_multiple_of(2) {
            whole.to_string()
        } else {
            format!("{whole}.5")
        }
    }

    fn charged_move(&self, direction: Vec2) -> RecordedMove {
        RecordedMove {
            direction,
            halves: self.charge_halves,
            motion: self.motion_prefix,
        }
    }

    fn reset_counter(&mut self) {
        self.charge_halves = BASE_CHARGE_HALVES;
        self.counter_pending = false;
    }

    pub fn next_motion(&self) -> MotionMode {
        self.motion_prefix.mode().unwrap_or_default()
    }

    pub fn motion_label(&self) -> String {
        let count = self.motion_prefix.0 % 3 + 1;
        format!("r / motion {count} {}", self.next_motion().label())
    }

    #[cfg(feature = "perf")]
    pub fn current_motion(&self, baseline: MotionMode) -> MotionMode {
        if self.teleport.is_some() {
            MotionMode::None
        } else if let Some(step) = self.step.as_ref().filter(|step| step.scripted_motion) {
            MotionMode::from_reduced(step.snapped)
        } else {
            baseline
        }
    }

    pub fn presentation_reduced(&self, baseline: MotionMode) -> bool {
        self.instant_presentation
            || self
                .step
                .as_ref()
                .filter(|step| step.scripted_motion)
                .map_or(baseline.reduced(), |step| step.snapped)
    }

    pub fn motion_input(&mut self, presses: u8) {
        if let Some(Teleport { work, .. }) = &mut self.teleport {
            self.motion_prefix.advance(presses);
            work.motion_prefix.advance(presses);
        } else {
            self.batch.cycle_input.motion_presses = presses;
        }
    }

    pub fn add_speed(&mut self, amount: u32) {
        self.counter_pending |= amount != 0;
        if let Some(Teleport { work, .. }) = &mut self.teleport {
            work.add_speed(amount);
        }
        self.charge_halves = self
            .charge_halves
            .saturating_add(amount.saturating_mul(2))
            .min(MAX_CHARGE_HALVES);
    }

    /// Resolved recording state and a deliberate start edge. Physical key
    /// release does not close the active cycle.
    pub fn hold_input(&mut self, down: bool, pressed: bool) {
        self.batch.hold_down = down;
        self.batch.hold_pressed = pressed;
    }

    pub fn recording(&self) -> bool {
        self.teleport.is_none() && self.batch.recording
    }

    pub fn replaying(&self) -> bool {
        self.teleport.is_some() || self.batch.replaying
    }

    pub fn cycle_depth(&self) -> usize {
        if self.teleport.is_some() {
            0
        } else {
            self.batch.open_cycles.len()
        }
    }

    /// Cycle boundaries are ordered after an older pending chord, but around
    /// directions pressed in the boundary's own update (open before, close after).
    pub fn cycle_input(&mut self, start: bool, end: bool, prior: Vec<Direction>) {
        self.batch.cycle_input = CycleInput {
            start,
            end,
            prior,
            ..default()
        };
    }

    pub fn mark_g_root(&mut self) {
        self.batch.cycle_input.root = true;
    }

    pub fn pen_input(&mut self, toggle: bool) {
        if toggle && self.teleport.is_some() {
            self.rebase_pen();
        } else {
            self.batch.cycle_input.toggle_pen = toggle;
        }
    }

    pub fn hold_label(&self) -> String {
        if let Some(Teleport { work, .. }) = &self.teleport {
            return work.hold_label();
        }
        if self.batch.recording {
            let recorded = self
                .batch
                .queue
                .iter()
                .filter(|action| matches!(action, RecordedAction::Move(_)))
                .count();
            if recorded == 0 {
                "g / recording".into()
            } else {
                format!("g / recorded {recorded}")
            }
        } else if self.batch.replaying {
            format!("g / playing {}", self.playback_moves_left())
        } else {
            "g / record".into()
        }
    }

    /// Count pending movement commands, including repeated bodies and the active
    /// batch segment. Blocked commands disappear as the interpreter skips them.
    /// Exact big integers keep even deeply nested 999-repeat cycles from wrapping.
    fn playback_moves_left(&self) -> BigUint {
        let mut remaining = self.batch.move_suffixes[self.batch.pc].clone();
        for cycle in self.batch.replay_cycles.iter().rev() {
            let RecordedAction::Open { end, .. } = self.batch.queue[cycle.start] else {
                unreachable!("replay cycles refer to Open instructions");
            };
            remaining += &self.batch.move_suffixes[cycle.start + 1] * (cycle.remaining - 1);
            remaining += &self.batch.move_suffixes[end + 1];
        }
        remaining += u32::from(self.batch.next_move.is_some());
        remaining += u32::from(self.batch.counted && self.moving());
        remaining
    }

    /// Cache each scope's remaining move count in one reverse pass. Memory and
    /// work depend on the authored program, not the number of replay iterations.
    fn count_batch_moves(&mut self) {
        let mut suffixes = vec![BigUint::default(); self.batch.queue.len() + 1];
        let mut outer = Vec::new();
        let mut count = BigUint::default();
        for (index, action) in self.batch.queue.iter().enumerate().rev() {
            match action {
                RecordedAction::Move(_) => count += 1_u32,
                RecordedAction::TogglePen => {}
                RecordedAction::Open { times, .. } => {
                    count = outer.pop().expect("closed program") + count * times;
                }
                RecordedAction::Close { .. } => outer.push(std::mem::take(&mut count)),
            }
            suffixes[index] = count.clone();
        }
        self.batch.move_suffixes = suffixes;
    }

    pub fn nested_cycle_depth(&self) -> usize {
        self.batch
            .open_cycles
            .len()
            .saturating_sub(usize::from(self.batch.repeated_root))
    }

    pub fn has_nested_cycle(&self) -> bool {
        self.nested_cycle_depth() != 0
    }

    fn can_open_nested_cycle(&self) -> bool {
        // Leave a way to close and play a full cycle even with unused charge.
        self.counter_pending && self.batch.authored < MAX_BATCH_MOVES
    }

    pub fn g_hint(&self) -> String {
        if self.replaying() {
            self.hold_label()
        } else if !self.recording() {
            format!("g / open {}x", self.cycle_repeats())
        } else if self.can_open_nested_cycle() {
            format!("g / nest {}x", self.cycle_repeats())
        } else if self.has_nested_cycle() {
            "g / close cycle".into()
        } else {
            "g / play".into()
        }
    }

    /// Resolve the shared G edge after an older direction and this frame's
    /// counter input, but before admitting this frame's fresh direction.
    pub fn resolve_g(&mut self, input: &mut crate::command::CommandInput) {
        input.recording = self.recording();
        if self.replaying() {
            return;
        }
        if !self.recording() {
            input.recording = true;
            input.recording_started = true;
            input.g_root = true;
        } else if self.can_open_nested_cycle() {
            input.cycle_start = true;
        } else if self.has_nested_cycle() {
            input.cycle_end = true;
        } else {
            input.recording = false;
        }
    }

    pub fn record_prior(&mut self, prior: Vec<Direction>) {
        if self.batch.recording && !prior.is_empty() {
            self.record(axes(Direction::ALL.map(|d| prior.contains(&d))));
        }
    }

    fn begin_recording(&mut self) {
        self.batch.motion = std::mem::take(&mut self.motion_prefix);
        self.batch.next_scope = 0;
        self.batch.atomic_tail = None;
        self.batch.entry_pen = self.pen_down;
        self.batch.preview_pen = self.pen_down;
        self.batch.scan_pen = self.pen_down;
        self.batch.scan_end = false;
        self.batch.scan_stamps = [false; 2];
        self.batch.recording = true;
        self.batch.cursor = self.step.as_ref().map_or(self.position(), Step::endpoint);
        self.batch.queue.clear();
        self.batch.authored = 0;
        self.batch.repeated_root = false;
        self.batch.open_cycles.clear();
        self.batch.deferred_collisions = false;
        self.batch.pc = 0;
        self.batch.replay_cycles.clear();
        self.batch.next_move = None;
        self.batch.move_suffixes.clear();
        self.batch.counted = false;
        self.pending = None;
        self.held = [false; 4];
    }

    fn open_cycle(&mut self) {
        if self.batch.authored == MAX_BATCH_MOVES {
            return;
        }
        let start = self.batch.queue.len();
        self.batch.queue.push_back(RecordedAction::Open {
            times: self.cycle_repeats(),
            end: start, // Patched on P or automatic closure when recording stops.
            motion: std::mem::take(&mut self.motion_prefix),
        });
        self.batch.open_cycles.push((start, self.batch.preview_pen));
        self.batch.authored += 1;
        self.batch.deferred_collisions = true;
        self.reset_counter();
        self.held = [false; 4];
    }

    fn close_cycle(&mut self) {
        if let Some((start, entry_pen)) = self.batch.open_cycles.pop() {
            self.motion_prefix = MotionPrefix::default();
            let end = self.batch.queue.len();
            let RecordedAction::Open { end: target, .. } = &mut self.batch.queue[start] else {
                unreachable!("cycle starts always refer to Open instructions");
            };
            *target = end;
            self.batch.queue.push_back(RecordedAction::Close { start });
            let RecordedAction::Open { times, .. } = self.batch.queue[start] else {
                unreachable!()
            };
            // Preview already includes nested repeated effects for the first pass.
            // An even repeat count needs one more XOR of that body's net effect.
            if times.is_multiple_of(2) && self.batch.preview_pen != entry_pen {
                self.batch.preview_pen = !self.batch.preview_pen;
            }
            self.held = [false; 4];
        }
    }

    fn record(&mut self, direction: Vec2) {
        if direction == Vec2::ZERO || self.batch.authored == MAX_BATCH_MOVES {
            return;
        }
        // Once a cycle appears, its later repetitions determine the cursor.
        // Keep the commands, including currently blocked ones, and check every
        // repeated attempt at its actual replay position instead of expanding it.
        let allowed = if self.batch.deferred_collisions {
            [0, 0]
        } else {
            self.terrain.travel_halves(
                self.batch.cursor,
                [direction.x as i64, direction.y as i64],
                self.charged_move(direction).halves,
            )
        };
        if self.batch.deferred_collisions || allowed != [0, 0] {
            self.batch
                .queue
                .push_back(RecordedAction::Move(self.charged_move(direction)));
            self.batch.authored += 1;
            self.batch.cursor = self.batch.cursor.advance(allowed);
            self.motion_prefix = MotionPrefix::default();
            self.reset_counter();
        }
    }

    /// Find the next actual movement without expanding repeats. A wholly blocked
    /// iteration cannot change position; skip identical blocked repetitions while
    /// applying their summarized pen parity. Closed moving paths are NOT skipped.
    fn next_recorded_move(&mut self, from: Position, predecessor_scope: Option<u64>) -> Scan {
        while let Some(action) = self.batch.queue.get(self.batch.pc).copied() {
            if self.work_left == 0 {
                return Scan::Yield;
            }
            self.work_left -= 1;
            self.batch.pc += 1;
            match action {
                RecordedAction::TogglePen => {
                    self.batch.scan_pen = !self.batch.scan_pen;
                    self.batch.scan_stamps[usize::from(self.batch.scan_pen)] = true;
                }
                RecordedAction::Move(recorded) => {
                    if self.terrain.travel_halves(
                        from,
                        [recorded.direction.x as i64, recorded.direction.y as i64],
                        recorded.halves,
                    ) != [0, 0]
                    {
                        for cycle in &mut self.batch.replay_cycles {
                            cycle.moved = true;
                        }
                        let cycle = self.batch.replay_cycles.last();
                        let inherited = cycle.map_or(self.batch.motion.mode(), |cycle| cycle.mode);
                        let mode = recorded.motion.resolve(inherited);
                        return Scan::Move(PreparedMove {
                            movement: recorded,
                            mode,
                            atomic_scope: cycle.and_then(|cycle| cycle.atomic_scope),
                            draw: self.batch.scan_pen,
                            stamps: std::mem::take(&mut self.batch.scan_stamps),
                        });
                    }
                }
                RecordedAction::Open { times, end, motion } => {
                    if end == self.batch.pc {
                        self.batch.pc = end + 1;
                    } else {
                        let parent = self.batch.replay_cycles.last();
                        let inherited = parent.map_or(self.batch.motion.mode(), |cycle| cycle.mode);
                        let mut atomic_scope = parent.and_then(|cycle| cycle.atomic_scope);
                        let mode = motion.resolve(inherited);
                        if mode == Some(MotionMode::None) && inherited != mode {
                            self.batch.next_scope = self.batch.next_scope.wrapping_add(1);
                            atomic_scope = Some(self.batch.next_scope);
                        }
                        self.batch.replay_cycles.push(ReplayCycle {
                            start: self.batch.pc - 1,
                            remaining: times,
                            moved: false,
                            mode,
                            atomic_scope,
                        });
                    }
                }
                RecordedAction::Close { start } => {
                    let cycle = self.batch.replay_cycles.last_mut().expect("closed program");
                    debug_assert_eq!(cycle.start, start);
                    if cycle.remaining > 1 && cycle.moved {
                        cycle.remaining -= 1;
                        cycle.moved = false;
                        self.batch.pc = start + 1;
                    } else {
                        if cycle.remaining > 1 && self.batch.cycle_parities[start] {
                            // A stationary repeated body with odd parity executes
                            // both transition polarities, even when repetitions skip.
                            self.batch.scan_stamps = [true; 2];
                        }
                        if (cycle.remaining - 1) % 2 == 1 && self.batch.cycle_parities[start] {
                            self.batch.scan_pen = !self.batch.scan_pen;
                        }
                        let scope = cycle.atomic_scope;
                        self.batch.replay_cycles.pop();
                        let enclosing_scope = self
                            .batch
                            .replay_cycles
                            .last()
                            .and_then(|cycle| cycle.atomic_scope);
                        if scope.is_some() && scope == predecessor_scope && scope != enclosing_scope
                        {
                            self.batch.atomic_tail = Some((
                                self.batch.scan_pen,
                                std::mem::take(&mut self.batch.scan_stamps),
                            ));
                        }
                    }
                }
            }
        }
        Scan::End
    }

    fn batch_text(&self) -> String {
        let mut text = String::new();
        self.batch.motion.write_text(&mut text);
        if !self.batch.repeated_root {
            text.push('g');
        }
        for action in &self.batch.queue {
            match action {
                RecordedAction::Move(movement) => movement.write_text(&mut text),
                RecordedAction::TogglePen => text.push(';'),
                RecordedAction::Open { times, motion, .. } => {
                    motion.write_text(&mut text);
                    if *times == 1 {
                        // An explicit half-cell prefix opens a one-pass nested cycle.
                        text.push('f');
                    } else {
                        write_charge(&mut text, *times);
                    }
                    text.push('g');
                }
                RecordedAction::Close { .. } => text.push('g'),
            }
        }
        if !self.batch.repeated_root {
            text.push('g');
        }
        text
    }

    fn begin_teleport(&mut self, scope: Option<u64>) {
        let work =
            crate::profile::timed(crate::profile::Stage::NoneClone, || Box::new(self.clone()));
        self.teleport = Some(Teleport {
            work,
            scope,
            arrived: false,
        });
    }

    fn replay_next(&mut self, baseline: MotionMode, viewport: Vec2, private: bool) -> bool {
        if !private && self.batch.motion.mode() == Some(MotionMode::None) {
            self.begin_teleport(None);
            return false;
        }
        if self.work_left == 0 {
            return false;
        }
        // Reserve one unit for possible movement advancement as well as scan work.
        self.work_left -= 1;
        if self.batch.next_move.is_none() && !self.batch.scan_end {
            match self.next_recorded_move(self.position(), None) {
                Scan::Move(next) => self.batch.next_move = Some(next),
                Scan::End => self.batch.scan_end = true,
                Scan::Yield => return false,
            }
        }
        if let Some(prepared) = self.batch.next_move {
            if !private && prepared.atomic_scope.is_some() {
                self.begin_teleport(prepared.atomic_scope);
                return false;
            }
            let recorded = prepared.movement;
            let delta = self.terrain.travel_halves(
                self.position(),
                [recorded.direction.x as i64, recorded.direction.y as i64],
                recorded.halves,
            );
            let successor = if self.batch.scan_end {
                None
            } else {
                match self.next_recorded_move(self.position().advance(delta), prepared.atomic_scope)
                {
                    Scan::Move(next) => Some(next),
                    Scan::End => {
                        self.batch.scan_end = true;
                        None
                    }
                    Scan::Yield => return false,
                }
            };
            // The successor is classified before admission for final-only landing.
            self.batch.next_move = successor;
            self.pen_down = prepared.draw;
            if prepared.stamps[1] {
                self.stamp_tail();
            }
            let mode = prepared.mode.unwrap_or(baseline);
            let sound = self.start_distance(
                recorded.direction,
                recorded.halves,
                mode.reduced(),
                viewport,
                self.batch.scan_end,
                !self.batch.counted,
            );
            if let Some(step) = &mut self.step {
                step.scripted_motion = prepared.mode.is_some();
                if !self.batch.counted {
                    self.last_move = self.batch_text();
                }
                self.batch.counted = true;
                if mode == MotionMode::None {
                    self.finish();
                    if let Some((down, stamps)) = self.batch.atomic_tail.take() {
                        self.pen_down = down;
                        if stamps[1] {
                            self.stamp_tail();
                        }
                    }
                    self.instant_presentation = true;
                    if self.batch.scan_end {
                        self.finish_replay();
                    }
                }
                return sound;
            }
        }
        self.finish_replay();
        false
    }

    fn finish_replay(&mut self) {
        self.pen_down = self.batch.scan_pen;
        if std::mem::take(&mut self.batch.scan_stamps)[1] {
            self.stamp_tail();
        }
        if !self.batch.counted
            && self
                .batch
                .queue
                .iter()
                .any(|a| matches!(a, RecordedAction::TogglePen))
        {
            self.last_move = self.batch_text();
        }
        self.batch.replaying = false;
        self.held = [false; 4];
        self.repeat_left = FIRST_REPEAT;
    }

    fn start(&mut self, direction: Vec2, baseline: MotionMode, viewport: Vec2) -> bool {
        let movement = self.charged_move(direction);
        let mode = movement.motion.mode().unwrap_or(baseline);
        let sound = self.start_distance(
            direction,
            movement.halves,
            mode.reduced(),
            viewport,
            true,
            true,
        );
        if let Some(step) = &mut self.step {
            step.scripted_motion = movement.motion.mode().is_some();
            self.last_move.clear();
            movement.write_text(&mut self.last_move);
            self.motion_prefix = MotionPrefix::default();
            self.reset_counter();
            if mode == MotionMode::None {
                self.finish();
                self.instant_presentation = true;
            }
        }
        sound
    }

    #[cfg(test)]
    fn start_step(
        &mut self,
        direction: Vec2,
        speed: u32,
        reduced: bool,
        viewport: Vec2,
        mission_landing: bool,
        count_move: bool,
    ) -> bool {
        self.start_distance(
            direction,
            speed * 2,
            reduced,
            viewport,
            mission_landing,
            count_move,
        )
    }

    fn start_distance(
        &mut self,
        direction: Vec2,
        halves: u32,
        reduced: bool,
        viewport: Vec2,
        mission_landing: bool,
        count_move: bool,
    ) -> bool {
        debug_assert_ne!(direction, Vec2::ZERO);
        let from = self.position();
        let allowed =
            self.terrain
                .travel_halves(from, [direction.x as i64, direction.y as i64], halves);
        if allowed == [0, 0] || (count_move && !self.count_move()) {
            return false;
        }
        if reduced {
            if self.pen_down {
                self.ink.record_exact(from, allowed, 1.0);
            }
            if mission_landing && let Some(cell) = from.advance(allowed).whole_cell() {
                self.landings.push(cell);
            }
        }
        let endpoint = from.advance(allowed);
        let delta = std::array::from_fn(|axis| endpoint.cell[axis].wrapping_sub(self.cell[axis]));
        let fraction = from.fraction();
        self.camera = contained_camera(self.camera, fraction * CELL - self.camera_bias, viewport);
        let camera_end = destination_camera(
            self.camera,
            delta,
            self.camera_bias - endpoint.fraction() * CELL,
            viewport,
        );
        self.step = Some(Step {
            // Pose follows actual travel, not the blocked component of held input.
            direction: Vec2::new(allowed[0].signum() as f32, allowed[1].signum() as f32),
            delta,
            from,
            halves: allowed,
            elapsed: 0.0,
            duration: travel_seconds_fractional(allowed),
            camera_from: self.camera,
            camera_end,
            draw: self.pen_down,
            scripted_motion: false,
            snapped: reduced,
            sounded: reduced,
            mission_landing,
        });
        reduced
    }

    fn finish(&mut self) -> bool {
        let Some(step) = self.step.take() else {
            return false;
        };
        if step.draw {
            self.ink.record_exact(step.from, step.halves, 1.0);
        }
        let endpoint = step.endpoint();
        // Rendering never converts a huge cell to f32; rebase by whole cells only.
        self.cell = endpoint.cell;
        self.half_cell = endpoint.half;
        if !step.snapped
            && step.mission_landing
            && let Some(cell) = endpoint.whole_cell()
        {
            self.landings.push(cell);
        }
        self.camera = step.camera_end;
        if step.mission_landing && self.stop_at.is_some() && self.stop_at == endpoint.whole_cell() {
            self.pending = None;
            self.held = [false; 4];
        }
        !step.sounded
    }

    /// None presents live moves immediately and commits a whole replay atomically.
    /// Bounded chunks keep huge nested programs interruptible without displaying
    /// their intermediate poses, ink, move totals, or eligible landings.
    pub fn tick_mode(
        &mut self,
        dt: f32,
        presses: &[Direction],
        down: [bool; 4],
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
    ) -> bool {
        let _span = crate::profile::span(crate::profile::Stage::Motion);
        self.instant_presentation = false;
        if !focused {
            self.teleport = None;
            return self.tick_inner(dt, presses, down, false, mode, viewport, false);
        }
        if let Some(mut teleport) = self.teleport.take() {
            self.landings.clear();
            // Distance changes are already forwarded to the private work.
            teleport.work.work_left = TELEPORT_STEPS_PER_UPDATE;
            teleport.work.camera_bias = self.camera_bias;
            return self.advance_teleport(teleport, viewport);
        }
        // Keep the process-wide diagnostics/accessibility flags as fallbacks for
        // unprefixed scripts. Their existing None path also settles older steps.
        if mode == MotionMode::None
            && self.batch.motion.mode().is_none()
            && self.step.as_ref().is_none_or(|step| !step.scripted_motion)
        {
            let releasing =
                (self.batch.recording || self.batch.hold_pressed) && !self.batch.hold_down;
            if releasing || self.batch.replaying {
                self.begin_teleport(None);
                let mut teleport = self.teleport.take().expect("started above");
                let arrival = teleport
                    .work
                    .tick_inner(dt, presses, down, true, mode, viewport, true);
                self.landings.clear();
                let completed = self.advance_teleport(teleport, viewport);
                return completed || (arrival && self.teleport.is_none());
            }
        }
        let arrival = self.tick_inner(dt, presses, down, true, mode, viewport, false);
        if let Some(teleport) = self.teleport.take() {
            return self.advance_teleport(teleport, viewport) || arrival;
        }
        if mode == MotionMode::None && self.step.as_ref().is_some_and(|step| !step.scripted_motion)
        {
            self.finish();
        }
        arrival
    }

    fn advance_teleport(&mut self, mut teleport: Teleport, viewport: Vec2) -> bool {
        let _span = crate::profile::span(crate::profile::Stage::NoneWork);
        let work = &mut teleport.work;
        loop {
            work.finish();
            let scope_done = teleport.scope.is_some()
                && (work.batch.scan_end
                    || work
                        .batch
                        .next_move
                        .is_some_and(|next| next.atomic_scope != teleport.scope));
            if !work.batch.replaying || scope_done {
                if work.batch.replaying && work.batch.scan_end {
                    work.finish_replay();
                }
                let moved = if teleport.scope.is_some() {
                    teleport.arrived
                } else {
                    work.moves > self.moves || work.batch.counted
                };
                // Hidden detours must not pan the public camera.
                let visible = self.pose(true);
                let delta =
                    std::array::from_fn(|axis| work.cell[axis].wrapping_sub(visible.origin[axis]));
                work.camera = destination_camera(
                    visible.camera,
                    delta,
                    work.camera_bias - work.position().fraction() * CELL,
                    viewport,
                );
                work.instant_presentation = true;
                *self = *teleport.work;
                return moved;
            }
            if work.work_left == 0 {
                break;
            }
            teleport.arrived |= work.replay_next(MotionMode::Reduced, viewport, true);
        }
        // Copy exposes the admitted script while intermediate movement stays private.
        self.last_move.clone_from(&work.last_move);
        self.teleport = Some(teleport);
        false
    }

    /// Returns whether an arrival sound is due. At most one is admitted per update.
    /// `presses` contains deliberate edges; `down` is combined keyboard/pointer state.
    pub fn tick(
        &mut self,
        dt: f32,
        presses: &[Direction],
        down: [bool; 4],
        focused: bool,
        reduced: bool,
        viewport: Vec2,
    ) -> bool {
        self.tick_mode(
            dt,
            presses,
            down,
            focused,
            MotionMode::from_reduced(reduced),
            viewport,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_inner(
        &mut self,
        dt: f32,
        presses: &[Direction],
        down: [bool; 4],
        focused: bool,
        mode: MotionMode,
        viewport: Vec2,
        private: bool,
    ) -> bool {
        let reduced = mode.reduced();
        self.work_left = TELEPORT_STEPS_PER_UPDATE;
        self.landings.clear();
        if !focused {
            self.finish();
            self.cancel_input();
            self.focused = false;
            return false;
        }
        let cycle_input = std::mem::take(&mut self.batch.cycle_input);
        self.record_prior(cycle_input.prior);
        self.motion_prefix.advance(cycle_input.motion_presses);
        if std::mem::take(&mut self.batch.hold_pressed) && !self.batch.replaying {
            self.begin_recording();
            if cycle_input.root {
                if self.cycle_repeats() > 1 {
                    self.batch.repeated_root = true;
                    self.open_cycle();
                } else {
                    self.reset_counter();
                }
            }
        }
        if self.batch.recording && cycle_input.start {
            self.open_cycle();
        }
        if cycle_input.toggle_pen {
            self.execute_pen_toggle();
        }
        let releasing = self.batch.recording && !self.batch.hold_down;
        let presses = if self.batch.replaying { &[] } else { presses };
        let down = if self.batch.replaying {
            [false; 4]
        } else {
            down
        };
        let restored = !self.focused;
        self.focused = true;
        let stalled = dt > 0.25;
        if stalled {
            self.finish();
            self.pending = None;
            self.repeat_left = FIRST_REPEAT;
        }
        // Discard elapsed suspension time, not fresh edges delivered in this update.
        // Old held state cannot restart movement: only an explicit edge populates `held`.
        let dt = if stalled || restored {
            0.0
        } else {
            dt.max(0.0)
        };
        let previous = self.held;
        for (held, down) in self.held.iter_mut().zip(down) {
            *held &= down;
        }
        // Admit only fresh edges, so old keys cannot restart movement after focus loss.
        // Include same-update press/release taps in this intent, but not in held repeats.
        let mut intent = self.held;
        for &direction in presses {
            self.held[direction.index()] = down[direction.index()];
            intent[direction.index()] = true;
        }
        self.repeat_left -= dt;
        let was_moving = self.moving();
        let mut arrival = false;
        if self.batch.recording {
            // Record deliberate edges only; key holds cannot grow the queue.
            if !presses.is_empty() {
                self.record(axes(intent));
            }
            if cycle_input.end {
                self.close_cycle();
            }
            // Admit same-update direction taps before releasing the recording.
            if releasing {
                while !self.batch.open_cycles.is_empty() {
                    self.close_cycle();
                }
                self.motion_prefix = MotionPrefix::default();
                self.batch.recording = false;
                self.count_batch_moves();
                self.batch.cycle_parities = cycle_parities(&self.batch.queue);
                self.batch.scan_pen = self.batch.entry_pen;
                self.batch.replaying = !self.batch.queue.is_empty();
                self.batch.counted = false;
                self.held = [false; 4];
            }
        } else if !presses.is_empty() || self.held != previous {
            self.repeat_left = FIRST_REPEAT;
            let delta = axes(intent);
            self.pending = None;
            if delta != Vec2::ZERO {
                if was_moving {
                    self.pending = Some(Pending {
                        delta,
                        held: presses.is_empty() || presses.iter().any(|d| down[d.index()]),
                    });
                } else {
                    arrival |= self.start(delta, mode, viewport);
                }
            }
        }
        if was_moving {
            let step = self
                .step
                .as_mut()
                .expect("active step stays active until finish");
            step.camera_from = contained_camera(
                step.camera_from,
                step.from.fraction() * CELL - self.camera_bias,
                viewport,
            );
            step.camera_end = contained_camera(
                step.camera_end,
                step.endpoint().fraction() * CELL - self.camera_bias,
                viewport,
            );
            if reduced && !step.scripted_motion && !step.snapped {
                step.snapped = true;
                if step.draw {
                    self.ink.record_exact(step.from, step.halves, 1.0);
                }
                if step.mission_landing
                    && let Some(cell) = step.endpoint().whole_cell()
                {
                    self.landings.push(cell);
                }
                arrival |= !step.sounded;
                step.sounded = true;
            }
            step.elapsed += dt;
            // Avoid an extra display frame from accumulated sub-frame rounding.
            if step.elapsed + 0.000_01 >= step.duration {
                arrival |= self.finish();
            }
        }
        if !self.moving() && !self.batch.recording {
            if self.batch.replaying {
                arrival |= self.replay_next(mode, viewport, private);
            } else if let Some(pending) = self.pending.take() {
                let delta = if pending.held {
                    axes(self.held)
                } else {
                    pending.delta
                };
                if delta != Vec2::ZERO {
                    arrival |= self.start(delta, mode, viewport);
                }
            } else if !self.instant_presentation
                && self.repeat_left <= 0.0
                && axes(self.held) != Vec2::ZERO
            {
                arrival |= self.start(axes(self.held), mode, viewport);
                self.repeat_left = REPEAT;
            }
        }
        if self.presentation_reduced(mode) {
            self.blink_elapsed = None;
        } else {
            if let Some(age) = &mut self.blink_elapsed {
                *age += dt;
                if *age >= 0.140 {
                    self.blink_elapsed = None;
                }
            }
            if !self.moving() {
                self.blink_wait -= dt;
                if self.blink_wait <= 0.0 && self.blink_elapsed.is_none() {
                    self.blink_elapsed = Some(0.0);
                    self.blink_wait = 8.0;
                }
            }
        }
        self.camera = contained_camera(
            self.camera,
            self.position().fraction() * CELL - self.camera_bias,
            viewport,
        );
        arrival
    }

    pub fn pose(&self, reduced: bool) -> Pose {
        let reduced = self.presentation_reduced(MotionMode::from_reduced(reduced));
        let mut pose = Pose {
            origin: self.cell,
            ground: self.position().fraction() * CELL,
            camera: self.camera,
            face: Vec2::ZERO,
            eye_height: 1.0,
        };
        if let Some(step) = &self.step {
            let u = (step.elapsed / step.duration).clamp(0.0, 1.0);
            let travel = step.travel();
            let travel = f64::from(travel);
            // Preserve the ordinary shuffle's coordinate frame. Long boosts
            // move the visual origin by whole cells during travel, keeping the
            // player, camera and sampled terrain close to GPU-space zero.
            let origin_delta = if step.delta.iter().any(|axis| axis.abs() > REBASE_DISTANCE) {
                step.delta.map(|axis| (axis as f64 * travel).round() as i64)
            } else {
                [0, 0]
            };
            let rebase = pixel_delta(origin_delta);
            let pixels = step.pixels();
            let from = step.from.fraction().as_dvec2() * f64::from(CELL);
            pose.origin = offset(self.cell, origin_delta);
            pose.ground = (from + pixels * travel - rebase).as_vec2();
            pose.camera = (step
                .camera_from
                .as_dvec2()
                .lerp(pixel_delta(step.delta) + step.camera_end.as_dvec2(), travel)
                - rebase)
                .as_vec2();
            if !reduced && !step.snapped {
                let p = (PI * u).sin();
                // Only the face anticipates the direction; the ink never leans,
                // lifts, breathes or changes width, even on a retraced path.
                pose.face = Vec2::new(step.direction.x * 1.5, step.direction.y * 1.2) * p;
            }
        }
        if !reduced && let Some(t) = self.blink_elapsed {
            pose.eye_height = if t < 0.055 {
                1.0 - 0.9 * smoothstep(t / 0.055)
            } else if t < 0.075 {
                0.1
            } else {
                0.1 + 0.9 * smoothstep((t - 0.075) / 0.065)
            };
        }
        pose
    }
}

#[cfg(test)]
pub fn advance_frames(motion: &mut Motion, seconds: f32, reduced: bool, viewport: Vec2) -> bool {
    let mut remaining = seconds;
    let mut arrival = false;
    let mut landings = Vec::new();
    while remaining > 0.0 {
        let dt = remaining.min(1.0 / 120.0);
        arrival |= motion.tick(dt, &[], [false; 4], true, reduced, viewport);
        landings.extend_from_slice(motion.landings());
        remaining -= dt;
    }
    motion.landings = landings;
    arrival
}

#[cfg(test)]
mod tests {
    use super::*;
    const VIEW: Vec2 = Vec2::new(960.0, 640.0);
    const NONE: [bool; 4] = [false; 4];

    fn tick(m: &mut Motion, dt: f32, presses: &[Direction], down: [bool; 4]) -> bool {
        m.tick(dt, presses, down, true, false, VIEW)
    }

    #[test]
    fn half_distances_are_exact_in_every_direction_and_at_large_coordinates() {
        for reduced in [false, true] {
            for origin in [
                [0, 0],
                [16_777_217, -16_777_217],
                [i64::MAX - 3, i64::MIN + 3],
            ] {
                for direction in [
                    Vec2::X,
                    Vec2::NEG_X,
                    Vec2::Y,
                    Vec2::NEG_Y,
                    Vec2::ONE,
                    -Vec2::ONE,
                ] {
                    for charge in [1, 2, 5, 151, 999] {
                        let mut m = Motion {
                            cell: origin,
                            ..default()
                        };
                        m.add_speed(charge - 1);
                        m.subtract_half();
                        let expected = Position::whole(origin).advance([
                            direction.x as i64 * i64::from(charge * 2 - 1),
                            direction.y as i64 * i64::from(charge * 2 - 1),
                        ]);
                        m.start(direction, MotionMode::from_reduced(reduced), VIEW);
                        assert_eq!(m.cycle_repeats(), 1);
                        assert_eq!(m.distance_label(), "1");
                        advance_frames(&mut m, MAX_TRAVEL_SECONDS + 0.01, reduced, VIEW);
                        assert_eq!(m.exact_position(), expected);
                        assert!(
                            m.landings().is_empty(),
                            "fractional endpoint is not a mission landing"
                        );
                        assert_eq!(m.pose(reduced).ground, expected.fraction() * CELL);
                        assert_eq!(m.moves(), 1);
                    }
                }
            }
        }
    }

    #[test]
    fn minus_half_is_bounded_and_a_blocked_move_retains_the_charge() {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        m.add_speed(1);
        for expected in ["1.5", "1", "0.5", "0.5"] {
            m.subtract_half();
            assert_eq!(m.distance_label(), expected);
            m.start(Vec2::X, MotionMode::Full, VIEW);
            assert!(!m.moving());
            assert_eq!(m.distance_label(), expected);
        }
        m.add_speed(u32::MAX);
        assert_eq!(m.distance_label(), "999");
        m.subtract_half();
        assert_eq!(m.distance_label(), "998.5");
        m.add_speed(1);
        assert_eq!(m.distance_label(), "999");
        assert_eq!(m.moves(), 0);
    }

    #[test]
    fn half_batch_replays_exactly_and_only_its_final_whole_landing_qualifies() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            for _ in 0..2 {
                m.subtract_half();
                tick(&mut m, 0.0, &[Direction::Right], NONE);
            }
            assert_eq!(m.batch.cursor, Position::whole([1, 0]));
            m.hold_input(false, false);
            m.tick(0.0, &[], NONE, true, reduced, VIEW);
            advance_frames(&mut m, STEP_SECONDS + 0.001, reduced, VIEW);
            if !reduced {
                assert!(m.landings().is_empty());
            }
            assert_eq!(m.moves(), 1);
            advance_frames(&mut m, STEP_SECONDS + 0.001, reduced, VIEW);
            assert_eq!(m.exact_position(), Position::whole([1, 0]));
            assert!(!m.replaying());
            if !reduced {
                assert_eq!(m.landings(), &[[1, 0]]);
            }
            assert_eq!(m.moves(), 1);
        }
    }

    #[test]
    fn whole_moves_from_fractional_positions_keep_the_half_bit_and_interrupt_on_path() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.subtract_half();
            m.start(Vec2::NEG_X, MotionMode::from_reduced(reduced), VIEW);
            advance_frames(&mut m, STEP_SECONDS, reduced, VIEW);
            m.start(Vec2::Y, MotionMode::from_reduced(reduced), VIEW);
            advance_frames(&mut m, STEP_SECONDS, reduced, VIEW);
            assert_eq!(m.exact_position().axis_label(0), "-0.5");
            assert_eq!(m.exact_position().axis_label(1), "1");
            assert!(m.landings().is_empty());
            m.start(Vec2::Y, MotionMode::from_reduced(reduced), VIEW);
            m.tick(STEP_SECONDS * 0.4, &[], NONE, true, reduced, VIEW);
            let before = m.pose(reduced);
            m.interrupt();
            assert_eq!(m.exact_position().axis_label(0), "-0.5");
            let after = m.pose(reduced);
            assert_eq!(
                after.camera,
                before.camera + relative(before.origin, after.origin) * CELL
            );
            assert!(m.landings().is_empty());
        }
    }

    #[test]
    fn fractional_charge_rounds_up_for_whole_cycle_counts() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        m.add_speed(2);
        m.subtract_half();
        m.cycle_input(true, false, vec![]);
        tick(&mut m, 0.0, &[], NONE);
        assert_eq!(m.distance_label(), "1");
        m.subtract_half();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        advance_frames(&mut m, STEP_SECONDS * 4.0, false, VIEW);
        assert_eq!(m.exact_position().axis_label(0), "1.5");
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn motion_prefix_cycles_normal_partly_none_and_wraps() {
        let mut motion = Motion::default();
        for (expected, label) in [
            (MotionMode::Full, "1 normal"),
            (MotionMode::Reduced, "2 partly"),
            (MotionMode::None, "3 none"),
            (MotionMode::Full, "1 normal"),
            (MotionMode::Reduced, "2 partly"),
        ] {
            assert_eq!(motion.next_motion(), expected);
            assert_eq!(motion.motion_label(), format!("r / motion {label}"));
            motion.motion_prefix.advance(1);
        }
    }

    fn run_script(motion: &mut Motion, text: &str) -> bool {
        let mut sound = false;
        for command in crate::command::parse(text).expect("valid test script") {
            let input = command.input(motion);
            sound |= motion.handle_input(input, 0.0, true, MotionMode::Full, VIEW);
        }
        sound
    }

    #[test]
    fn scripted_motion_latches_when_a_live_move_begins_and_resets_after_it() {
        let mut m = Motion::default();
        assert!(!run_script(&mut m, "lrr"));
        assert_eq!(m.public_travel(m.cell).unwrap().1, Vec2::ZERO);
        assert_eq!(m.next_motion(), MotionMode::None);
        assert!(tick(&mut m, STEP_SECONDS, &[], NONE));
        assert!(run_script(&mut m, "k"));
        assert_eq!(m.cell, [1, 1]);
        assert_eq!(m.landings(), &[[1, 1]]);
        assert!(!m.moving());
        assert_eq!(m.last_move_text(), Some("rrk"));
        assert_eq!(m.next_motion(), MotionMode::Full);
        assert!(!run_script(&mut m, "h"));
        assert!(m.moving());
        assert_eq!(m.public_travel(m.cell).unwrap().1, Vec2::ZERO);
    }

    #[test]
    fn scripted_motion_scopes_apply_to_batch_nested_cycles_and_individual_legs() {
        let mut m = Motion::default();
        let script = "rglrrrjrrfgaglgkgkg";
        assert!(run_script(&mut m, script)); // The G prefix makes L partly.
        assert_eq!(m.position_cell(), [1, 0]);
        assert!(m.moving());
        assert!(m.landings().is_empty());
        assert_eq!(m.last_move_text(), Some(script));

        assert!(!tick(&mut m, STEP_SECONDS, &[], NONE)); // J is explicitly normal.
        assert_eq!(m.position_cell(), [1, 0]);
        assert!(m.moving());
        assert!(m.landings().is_empty());

        assert!(tick(&mut m, STEP_SECONDS, &[], NONE)); // Nested cycle publishes once.
        assert_eq!(m.cell, [3, 0]);
        assert!(!m.moving() && m.replaying());
        assert!(m.landings().is_empty());
        assert_eq!(m.moves(), 1);

        assert!(tick(&mut m, 0.0, &[], NONE)); // G's partly mode resumes for K.
        assert_eq!(m.position_cell(), [3, 1]);
        assert!(m.moving());
        assert_eq!(m.landings(), &[[3, 1]]);
        assert!(!tick(&mut m, STEP_SECONDS, &[], NONE));
        assert!(!m.replaying());
        assert_eq!(m.next_motion(), MotionMode::Full);
    }

    #[test]
    fn scripted_final_instant_leg_settles_the_batch_and_terminal_pen_in_one_update() {
        let mut m = Motion::default();
        assert!(run_script(&mut m, "grrl;g"));
        assert_eq!(m.exact_position(), Position::whole([1, 0]));
        assert_eq!(m.landings(), &[[1, 0]]);
        assert_eq!(m.moves(), 1);
        assert!(!m.pen_down());
        assert!(!m.moving() && !m.replaying());
    }

    #[test]
    fn scripted_instant_cycles_publish_separately_in_repeated_parent() {
        let mut m = Motion::default();
        assert!(run_script(&mut m, "gagrrfgllggg"));
        assert_eq!(m.cell, [2, 0]);
        assert!(m.replaying());
        assert!(m.landings().is_empty());
        assert!(tick(&mut m, 0.0, &[], NONE));
        assert_eq!(m.cell, [4, 0]);
        assert!(!m.replaying());
        assert_eq!(m.landings(), &[[4, 0]]);
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn scripted_instant_cycle_or_batch_stays_private_until_commit_or_cancel() {
        let repeat = "d".repeat(6); // 31×31 nested repetitions exceed a frame's work budget.
        let cycle_body = format!("g{repeat}glhgk");
        for whole_batch in [false, true] {
            let script = if whole_batch {
                format!("rrg{repeat}{cycle_body}g;kg")
            } else {
                format!("grr{repeat}{cycle_body};gkg")
            };
            for cancel in [false, true] {
                let mut m = Motion::default();
                let revision = m.ink.revision();
                assert!(!run_script(&mut m, &script));
                assert!(m.teleport.is_some() && m.replaying());
                assert_eq!(m.cell, [0, 0]);
                assert_eq!(m.moves(), 0);
                assert_eq!(m.ink.revision(), revision);
                assert!(m.pen_down() && m.landings().is_empty());
                assert_eq!(m.last_move_text(), Some(script.as_str()));
                if cancel {
                    m.interrupt();
                    assert!(!tick(&mut m, 0.0, &[], NONE));
                    assert!(!m.replaying());
                    assert_eq!(m.cell, [0, 0]);
                    assert_eq!(m.moves(), 0);
                    assert_eq!(m.ink.revision(), revision);
                    assert!(m.pen_down());
                    continue;
                }
                let mut arrivals = 0;
                for _ in 0..20 {
                    arrivals += usize::from(tick(&mut m, 0.0, &[], NONE));
                    if m.teleport.is_none() {
                        break;
                    }
                    assert_eq!(m.cell, [0, 0]);
                    assert_eq!(m.ink.revision(), revision);
                    assert!(m.pen_down());
                }
                assert_eq!(arrivals, 1);
                assert_eq!(m.moves(), 1);
                assert!(!m.pen_down());
                assert!(m.ink.revision() > revision);
                if whole_batch {
                    assert!(!m.replaying());
                    assert_eq!(m.landings(), &[[0, 32]]);
                } else {
                    assert!(m.replaying());
                    assert_eq!(m.cell, [0, 31]);
                    assert!(m.landings().is_empty());
                    assert!(!tick(&mut m, 0.0, &[], NONE));
                    assert!(tick(&mut m, STEP_SECONDS, &[], NONE));
                    assert_eq!(m.landings(), &[[0, 32]]);
                }
            }
        }
    }

    #[test]
    fn unused_motion_prefixes_do_not_leak_from_a_closed_scope() {
        let mut m = Motion::default();
        assert!(!run_script(&mut m, "gfglrrgkrrg"));
        assert_eq!(m.last_move_text(), Some("gfglgkg"));
        assert!(m.moving());
        assert_eq!(m.next_motion(), MotionMode::Full);
    }

    #[test]
    fn no_motion_live_moves_finish_immediately_with_one_exact_landing_and_sound() {
        for (terrain, half, charge, expected) in [
            (Terrain::empty(), false, 999, "999"),
            (Terrain::blocks([[3, 0]]), false, 999, "2"),
            (Terrain::empty(), true, 3, "2.5"),
        ] {
            let mut m = Motion::new(terrain);
            m.add_speed(charge - 1);
            if half {
                m.subtract_half();
            }
            assert!(m.tick_mode(0.0, &[Direction::Right], NONE, true, MotionMode::None, VIEW));
            assert!(!m.moving());
            assert_eq!(m.exact_position().axis_label(0), expected);
            assert_eq!(m.moves(), 1);
            assert_eq!(m.distance_label(), "1");
            assert_eq!(m.landings().len(), usize::from(!half));
            assert!(!m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW));
            assert!(m.landings().is_empty());
        }
    }

    fn nested_teleport_fixture(terrain: Terrain, outer: u32, inner: u32) -> Motion {
        let mut m = Motion::new(terrain);
        m.begin_recording();
        m.batch.hold_down = true;
        m.add_speed(outer - 1);
        m.open_cycle();
        m.add_speed(inner - 1);
        m.open_cycle();
        m.record(Vec2::X);
        m.close_cycle();
        m.close_cycle();
        m.hold_input(false, false);
        m
    }

    #[test]
    fn no_motion_batch_matches_segment_replay_but_commits_only_its_final_endpoint() {
        for terrain in [
            Terrain::empty(),
            Terrain::blocks([[3, 0], [2, 2], [-1, -1]]),
            Terrain::new(42),
        ] {
            let mut none = nested_teleport_fixture(terrain, 3, 4);
            // A fractional suffix exercises exact endpoints and non-completion.
            none.subtract_half();
            none.record(Vec2::Y);
            let mut reference = none.clone();
            let (_, _) = replay(&mut reference, true, 100);
            assert!(none.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW));
            assert_eq!(none.exact_position(), reference.exact_position());
            assert_eq!(none.moves(), 1);
            assert!(!none.moving() && !none.replaying() && !none.recording());
            assert_eq!(
                none.landings(),
                reference.exact_position().whole_cell().as_slice()
            );
            let mut actual = none.ink.segments([0, 0], [-20, 20, -20, 20]);
            let mut expected = reference.ink.segments([0, 0], [-20, 20, -20, 20]);
            let sort = |segments: &mut Vec<(Vec2, Vec2)>| {
                segments.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")))
            };
            sort(&mut actual);
            sort(&mut expected);
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn huge_no_motion_cycles_are_bounded_and_keep_all_intermediate_state_private() {
        let mut m = nested_teleport_fixture(Terrain::empty(), 3, 999);
        let before = m.pose(true);
        let revision = m.ink.revision();
        assert!(!m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW));
        assert!(m.teleport.is_some() && m.replaying() && !m.recording());
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.moves(), 0);
        assert_eq!(m.ink.revision(), revision);
        assert!(m.landings().is_empty());
        assert!(m.trace_tip([0, 0]).is_none());
        assert_eq!(m.pose(true).ground, before.ground);
        assert_eq!(m.pose(true).camera, before.camera);
        assert!(m.hold_label().starts_with("g / playing "));
        m.add_speed(3);
        m.subtract_half();
        let mut sounds = 0;
        for _ in 0..20 {
            sounds += usize::from(m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW));
            if !m.replaying() {
                break;
            }
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.ink.revision(), revision);
            assert!(m.landings().is_empty());
        }
        assert_eq!(m.cell, [2997, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.landings(), &[[2997, 0]]);
        assert_eq!(m.distance_label(), "3.5");
        assert_eq!(sounds, 1);
        assert!(!m.replaying() && !m.moving());
    }

    #[test]
    fn pending_teleports_cancel_without_publishing_partial_results() {
        for focus_loss in [false, true] {
            let mut m = nested_teleport_fixture(Terrain::empty(), 999, 999);
            m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
            assert!(m.teleport.is_some());
            if focus_loss {
                m.tick_mode(0.0, &[], NONE, false, MotionMode::None, VIEW);
            } else {
                m.interrupt();
            }
            assert!(m.teleport.is_none());
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            assert!(m.landings().is_empty());
            assert_eq!(m.ink.revision(), 0);
            assert!(!m.recording() && !m.replaying());
        }
    }

    #[test]
    fn canceling_a_teleport_started_during_animation_also_stops_the_visible_step() {
        let mut m = nested_teleport_fixture(Terrain::empty(), 999, 999);
        m.tick(0.0, &[], NONE, true, false, VIEW);
        assert!(m.moving());
        m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW);
        assert!(m.teleport.is_some());
        m.interrupt();
        assert!(!m.moving() && !m.replaying() && !m.recording());
        assert!(m.landings().is_empty());
        assert_eq!(m.cell, [0, 0]);
    }

    #[test]
    fn no_motion_camera_does_not_follow_hidden_closed_path_detours() {
        let mut m = Motion::default();
        let camera = m.pose(true).camera;
        m.begin_recording();
        for direction in [Vec2::X, Vec2::NEG_X] {
            m.add_speed(998);
            m.record(direction);
        }
        m.hold_input(false, false);
        assert!(m.tick_mode(0.0, &[], NONE, true, MotionMode::None, VIEW));
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.pose(true).camera, camera);
        assert_eq!(m.moves(), 1);
    }

    fn cycle(m: &mut Motion, times: u32) {
        m.add_speed(times - 1);
        m.cycle_input(true, false, Vec::new());
        tick(m, 0.0, &[], NONE);
        assert_eq!(m.cycle_repeats(), 1);
    }

    fn close(m: &mut Motion) {
        m.cycle_input(false, true, Vec::new());
        tick(m, 0.0, &[], NONE);
    }

    fn replay(m: &mut Motion, reduced: bool, max_steps: usize) -> (usize, Vec<Cell>) {
        m.hold_input(false, false);
        let mut sounds = usize::from(m.tick(0.0, &[], NONE, true, reduced, VIEW));
        let mut landings = m.landings().to_vec();
        for _ in 0..max_steps {
            if !m.replaying() && !m.moving() {
                return (sounds, landings);
            }
            sounds += usize::from(if m.moving() {
                advance_frames(m, m.remaining_seconds(), reduced, VIEW)
            } else {
                m.tick(0.0, &[], NONE, true, reduced, VIEW)
            });
            landings.extend_from_slice(m.landings());
        }
        panic!("batch did not finish in {max_steps} steps");
    }

    #[test]
    fn travel_duration_is_monotonic_capped_and_uses_actual_checked_distance() {
        for distance in 1..=9 {
            assert_eq!(travel_seconds([distance, 0]), STEP_SECONDS);
        }
        let mut previous = STEP_SECONDS;
        for distance in 10..=MAX_COUNTER {
            let seconds = travel_seconds([i64::from(distance), 0]);
            assert!(seconds > previous && seconds <= MAX_TRAVEL_SECONDS);
            assert_eq!(seconds, travel_seconds([0, -i64::from(distance)]));
            assert_eq!(
                seconds,
                travel_seconds([i64::from(distance), -i64::from(distance)])
            );
            previous = seconds;
        }
        assert_eq!(travel_seconds([999, 0]), MAX_TRAVEL_SECONDS);
        assert_eq!(travel_seconds([i64::MAX, 0]), MAX_TRAVEL_SECONDS);
        let mut m = Motion::new(Terrain::blocks([[4, 0]]));
        m.add_speed(998);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        assert_eq!(
            m.step_seconds(),
            STEP_SECONDS,
            "a clipped three-cell move stays quick"
        );
    }

    #[test]
    fn capped_boost_finishes_face_camera_ink_and_sound_together_without_early_landing() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.add_speed(998);
            let first_sound = m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            assert_eq!(first_sound, reduced);
            assert_eq!(m.step_seconds(), MAX_TRAVEL_SECONDS);
            assert!(!advance_frames(&mut m, STEP_SECONDS, reduced, VIEW));
            assert!(
                m.moving(),
                "999 cells must not finish at the ordinary shuffle boundary"
            );
            assert_eq!(m.cell, [0, 0]);
            assert!(m.landings().is_empty());
            if !reduced {
                let pose = m.pose(false);
                assert!(
                    (pose.ground.x / CELL - 999.0 * smoothstep(STEP_SECONDS / MAX_TRAVEL_SECONDS))
                        .abs()
                        < 0.01
                );
                assert_eq!(m.trace_tip([0, 0]).unwrap().1.x * CELL, pose.ground.x);
            }
            let remaining = m.remaining_seconds();
            assert_eq!(advance_frames(&mut m, remaining, reduced, VIEW), !reduced);
            assert_eq!(m.cell, [999, 0]);
            assert_eq!(m.moves(), 1);
            assert!(!m.moving());
            assert_eq!(m.landings().is_empty(), reduced);
            assert!(!m.tick(0.0, &[], NONE, true, reduced, VIEW));
        }
    }

    #[test]
    fn hold_hint_tracks_recorded_segments_and_counts_down_through_the_active_move() {
        for reduced in [false, true] {
            let mut m = Motion::new(Terrain::empty());
            assert_eq!(m.hold_label(), "g / record");
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            assert_eq!(m.hold_label(), "g / recording");
            m.add_speed(4);
            tick(&mut m, 0.0, &[Direction::Right, Direction::Up], NONE);
            assert_eq!(m.hold_label(), "g / recorded 1");
            tick(&mut m, 0.0, &[Direction::Left], NONE);
            assert_eq!(m.hold_label(), "g / recorded 2");
            m.hold_input(false, false);
            m.tick(0.0, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.hold_label(), "g / playing 2");
            m.tick(STEP_SECONDS * 0.5, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.hold_label(), "g / playing 2");
            m.tick(STEP_SECONDS * 0.5, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.hold_label(), "g / playing 1");
            m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.hold_label(), "g / record");
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cell, [4, 5]);
        }
    }

    #[test]
    fn playback_hint_counts_nested_repetitions_and_suffixes_not_cycle_markers() {
        let mut m = Motion::new(Terrain::empty());
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        tick(&mut m, 0.0, &[Direction::Up], NONE); // Prefix: 1.
        cycle(&mut m, 3);
        cycle(&mut m, 2);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        close(&mut m);
        tick(&mut m, 0.0, &[Direction::Down], NONE); // Outer body: 2*2 + 1.
        close(&mut m);
        tick(&mut m, 0.0, &[Direction::Up], NONE); // Suffix: 1.
        assert_eq!(m.hold_label(), "g / recorded 5");
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        for remaining in (1..=17).rev() {
            assert_eq!(m.hold_label(), format!("g / playing {remaining}"));
            tick(&mut m, STEP_SECONDS, &[], NONE);
        }
        assert_eq!(m.hold_label(), "g / record");
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn playback_hint_handles_blocked_commands_and_skipped_cycle_iterations() {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        cycle(&mut m, 999);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        close(&mut m);
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        assert_eq!(m.hold_label(), "g / recorded 2");
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        assert_eq!(m.hold_label(), "g / playing 1");
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.hold_label(), "g / record");
        assert_eq!(m.cell, [-1, 0]);
    }

    #[test]
    fn playback_hint_is_exact_for_huge_nested_cycles_without_expanding_them() {
        let mut m = Motion::new(Terrain::empty());
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        for _ in 0..50 {
            cycle(&mut m, 999);
        }
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        assert_eq!(m.hold_label(), "g / recorded 2");
        m.hold_input(false, false); // Automatically close all cycles.
        tick(&mut m, 0.0, &[], NONE);
        let total = BigUint::from(999_u32).pow(50) * 2_u32;
        assert_eq!(m.hold_label(), format!("g / playing {total}"));
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.hold_label(), format!("g / playing {}", total - 1_u32));
        assert_eq!(m.batch.queue.len(), 102);
        m.interrupt();
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn hold_hint_does_not_count_an_older_live_step_as_batch_playback() {
        let mut m = Motion::new(Terrain::empty());
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[Direction::Up], NONE);
        assert_eq!(m.hold_label(), "g / recorded 1");
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        assert_eq!(m.hold_label(), "g / playing 1");
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.hold_label(), "g / playing 1");
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn interruption_cancels_huge_nested_cycles_without_promoting_an_intermediate_landing() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            cycle(&mut m, u32::MAX);
            cycle(&mut m, u32::MAX);
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            m.hold_input(false, false);
            m.tick(0.0, &[], NONE, true, reduced, VIEW);
            m.add_speed(5);
            m.interrupt();
            let stopped = if reduced { 1 } else { 0 };
            assert_eq!(m.cell, [stopped, 0]);
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cycle_repeats(), 6);
            assert!(m.landings().is_empty());
            assert!(!m.recording() && !m.replaying() && !m.moving());
            assert_eq!(m.cycle_depth(), 0);
            assert!(!m.tick(1.0, &[], [false, false, false, true], true, reduced, VIEW));
            assert_eq!(m.cell, [stopped, 0]);
            m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.cell, [stopped + 6, 0]);
            assert_eq!(m.moves(), 2);
        }
    }

    #[test]
    fn interruption_stops_a_boost_near_its_visible_position_and_discards_queued_motion() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.add_speed(300);
            m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            m.add_speed(3);
            m.tick(0.01, &[Direction::Up], NONE, true, reduced, VIEW);
            advance_frames(
                &mut m,
                travel_seconds([301, 0]) * 0.25 - 0.01,
                reduced,
                VIEW,
            );
            let expected = if reduced {
                Position::whole([301, 0])
            } else {
                Position::whole([47, 0]).advance([1, 0])
            };
            m.interrupt();
            assert_eq!(m.position(), expected);
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cycle_repeats(), 4);
            assert!(m.landings().is_empty());
            assert!(!m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW));
            assert_eq!(m.position(), expected);
            assert!(m.landings().is_empty());
            m.interrupt(); // Idle interruption is also harmless.
            assert!(m.landings().is_empty());
            assert_eq!(m.moves(), 1);
        }
    }

    #[test]
    fn interruption_snaps_forward_in_every_direction_and_preserves_the_camera() {
        for origin in [[0, 0], [i64::MAX - 5000, i64::MIN + 5000]] {
            for direction in [
                [1, 0],
                [-1, 0],
                [0, 1],
                [0, -1],
                [1, 1],
                [-1, 1],
                [1, -1],
                [-1, -1],
            ] {
                for speed in [1, 9, 16, 301, 999] {
                    for elapsed in [0.0, 0.06, 0.4, 0.5, 0.51, 0.9] {
                        let mut m = Motion {
                            cell: origin,
                            ..default()
                        };
                        let delta = Vec2::new(direction[0] as f32, direction[1] as f32);
                        m.start_step(delta, speed, false, VIEW, true, true);
                        advance_frames(
                            &mut m,
                            travel_seconds(direction.map(|axis| axis * i64::from(speed))) * elapsed,
                            false,
                            VIEW,
                        );
                        let before = m.pose(false);
                        let travel = m.public_travel(origin).unwrap().1.abs().max_element();
                        m.interrupt();
                        let halves = (travel * 2.0).ceil() as i64;
                        let expected =
                            Position::whole(origin).advance(direction.map(|axis| axis * halves));
                        assert_eq!(
                            m.position(),
                            expected,
                            "origin {origin:?}, direction {direction:?}, speed {speed}, elapsed {elapsed}"
                        );
                        assert!(!m.moving());
                        assert!(!m.terrain().blocked(m.cell));
                        assert_eq!(m.moves(), 1);
                        assert_eq!(m.landings().is_empty(), halves == 0 || halves % 2 != 0);
                        let after = m.pose(false);
                        let rebased_camera =
                            after.camera + relative(after.origin, before.origin) * CELL;
                        assert!((rebased_camera - before.camera).abs().max_element() < 0.1);
                        assert_eq!(after.ground, expected.fraction() * CELL);
                        assert_eq!(after.face, Vec2::ZERO);
                        assert!(!tick(&mut m, STEP_SECONDS, &[], NONE));
                        assert_eq!(m.position(), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn interruption_snaps_forward_from_fractional_starts_and_respects_clipped_endpoints() {
        for direction in [
            Vec2::X,
            Vec2::NEG_X,
            Vec2::Y,
            Vec2::NEG_Y,
            Vec2::ONE,
            Vec2::new(-1.0, 1.0),
        ] {
            for (halves, elapsed, stopped) in [(1, 0.06, 1), (3, 0.5, 2), (3, 0.95, 3)] {
                let mut m = Motion::new(Terrain::empty());
                m.half_cell = [1, 1];
                let from = m.position();
                m.start_distance(direction, halves, false, VIEW, true, true);
                tick(&mut m, STEP_SECONDS * elapsed, &[], NONE);
                m.interrupt();
                let expected =
                    from.advance([direction.x as i64 * stopped, direction.y as i64 * stopped]);
                assert_eq!(m.position(), expected);
            }
        }
        let mut m = Motion::new(Terrain::blocks([[4, 0], [0, 1]]));
        m.add_speed(998);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        let duration = m.step_seconds();
        advance_frames(&mut m, duration * 0.9, false, VIEW);
        m.interrupt();
        assert_eq!(m.position(), Position::whole([3, 0]));
        assert_eq!(m.landings(), &[[3, 0]]);
    }

    #[test]
    fn interruption_discards_unclosed_recording_and_preserves_unused_charge() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        cycle(&mut m, 10);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.add_speed(5);
        m.interrupt();
        m.hold_input(false, false);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cycle_repeats(), 6);
        assert!(!m.recording() && !m.replaying());
        assert_eq!(m.cycle_depth(), 0);
    }

    #[test]
    fn ten_cycles_repeat_the_charged_square_as_one_move_with_one_final_landing() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            m.add_speed(1);
            m.add_speed(3);
            m.add_speed(5);
            assert_eq!(m.cycle_repeats(), 10);
            m.cycle_input(true, false, Vec::new());
            tick(&mut m, 0.0, &[], NONE);
            assert_eq!(m.cycle_repeats(), 1);
            assert_eq!(m.hold_label(), "g / recording");
            for direction in Direction::ALL {
                m.add_speed(5);
                tick(&mut m, 0.0, &[direction], NONE);
            }
            close(&mut m);
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            assert_eq!(replay(&mut m, reduced, 42), (40, vec![[0, 0]]));
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cycle_repeats(), 1);
        }
    }

    #[test]
    fn nested_cycles_auto_close_and_suffixes_follow_all_repetitions() {
        for auto_close in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[Direction::Left], NONE);
            close(&mut m); // Unmatched P does nothing.
            cycle(&mut m, 3);
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            cycle(&mut m, 2);
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            if !auto_close {
                close(&mut m);
                close(&mut m);
                close(&mut m); // Also harmless after valid closures.
                tick(&mut m, 0.0, &[Direction::Down], NONE);
            }
            let expected = [-1 + 3 * 2, 3 - i64::from(!auto_close)];
            let (sounds, landings) = replay(&mut m, false, 14);
            assert_eq!(sounds, 10 + usize::from(!auto_close));
            assert_eq!(landings, [expected]);
            assert_eq!(m.cell, expected);
            assert_eq!(m.moves(), 1);
        }
    }

    #[test]
    fn repeated_commands_recheck_walls_and_keep_initially_blocked_body_taps() {
        for reduced in [false, true] {
            let mut m = Motion::new(Terrain::blocks([[1, 0], [2, 1]]));
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            cycle(&mut m, 3);
            tick(&mut m, 0.0, &[Direction::Right], NONE); // Blocked only on iteration 1.
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            close(&mut m);
            // Must follow the repeated endpoint [2, 3], not the first pass [0, 1].
            m.add_speed(2);
            tick(&mut m, 0.0, &[Direction::Down], NONE); // Clips at wall [2, 1].
            assert_eq!(replay(&mut m, reduced, 9), (6, vec![[2, 2]]));
            assert_eq!(m.cell, [2, 2]);
            assert_eq!(m.moves(), 1);
        }
    }

    #[test]
    fn huge_empty_and_blocked_nested_cycles_do_not_expand_or_hide_the_final_landing() {
        for reduced in [false, true] {
            for prefix in [false, true] {
                let mut m = Motion::new(Terrain::blocks([[1, 0], [1, 1]]));
                m.hold_input(true, true);
                tick(&mut m, 0.0, &[], NONE);
                if prefix {
                    tick(&mut m, 0.0, &[Direction::Up], NONE);
                }
                cycle(&mut m, u32::MAX);
                cycle(&mut m, u32::MAX);
                close(&mut m); // Empty inner loop.
                cycle(&mut m, u32::MAX);
                tick(&mut m, 0.0, &[Direction::Right], NONE); // Always blocked.
                assert!(m.batch.queue.len() < 10);
                let expected = if prefix { vec![[0, 1]] } else { vec![] };
                assert_eq!(replay(&mut m, reduced, 3), (usize::from(prefix), expected));
                assert_eq!(m.moves(), u64::from(prefix));
            }
        }
    }

    #[test]
    fn repeats_beyond_255_are_lazy_and_focus_loss_discards_the_remainder() {
        for times in [301, u32::MAX] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            cycle(&mut m, times);
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            close(&mut m);
            assert_eq!(m.batch.queue.len(), 3);
            if times == 301 {
                assert_eq!(replay(&mut m, false, 303), (301, vec![[301, 0]]));
                assert_eq!(m.moves(), 1);
            } else {
                m.hold_input(false, false);
                tick(&mut m, 0.0, &[], NONE);
                assert!(!m.tick(0.0, &[], NONE, false, false, VIEW));
                assert_eq!(m.cell, [1, 0]);
                assert!(m.landings().is_empty());
                tick(&mut m, STEP_SECONDS, &[], NONE);
                assert!(!m.moving());
                assert!(!m.replaying());
                assert_eq!(m.moves(), 1);
            }
        }
    }

    #[test]
    fn lazy_nested_replay_matches_bounded_expansion_across_seeded_obstacles_and_diagonals() {
        fn expand(program: &VecDeque<RecordedAction>, from: usize, to: usize) -> Vec<RecordedMove> {
            let mut moves = Vec::new();
            let mut pc = from;
            while pc < to {
                match program[pc] {
                    RecordedAction::Move(m) => moves.push(m),
                    RecordedAction::TogglePen => {}
                    RecordedAction::Open { times, end, .. } => {
                        let body = expand(program, pc + 1, end);
                        for _ in 0..times {
                            moves.extend_from_slice(&body);
                        }
                        pc = end;
                    }
                    RecordedAction::Close { .. } => panic!("expansion must skip closing markers"),
                }
                pc += 1;
            }
            moves
        }

        for seed in 0..64 {
            let mut m = Motion::new(Terrain::new(seed));
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            cycle(&mut m, 2 + seed as u32 % 3);
            for group in 0..3 {
                cycle(&mut m, 1 + (seed as u32 + group) % 4);
                for index in 0..4 {
                    let value = crate::world::mix(seed + u64::from(group * 4 + index));
                    let buttons = Direction::ALL.map(|d| value & (1 << d.index()) != 0);
                    let directions: Vec<_> = Direction::ALL
                        .into_iter()
                        .filter(|d| buttons[d.index()])
                        .collect();
                    m.add_speed(value as u32 % 6);
                    tick(&mut m, 0.0, &directions, NONE);
                }
                close(&mut m);
            }
            close(&mut m);
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            let expanded = expand(&m.batch.queue, 0, m.batch.queue.len());
            let mut at = [0, 0];
            let mut sounds = 0;
            for command in expanded {
                let delta = m.terrain.travel(
                    at,
                    [command.direction.x as i64, command.direction.y as i64],
                    command.halves / 2,
                );
                sounds += usize::from(delta != [0, 0]);
                at = offset(at, delta);
            }
            let expected_landings = if sounds > 0 { vec![at] } else { vec![] };
            assert_eq!(
                replay(&mut m, seed % 2 == 0, 220),
                (sounds, expected_landings),
                "seed {seed}"
            );
            assert_eq!(m.cell, at, "seed {seed}");
            assert_eq!(m.moves(), u64::from(sounds > 0));
        }
    }

    #[test]
    fn cycle_capacity_reserves_closures_and_full_input_does_not_consume_charge() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        for _ in 0..MAX_BATCH_MOVES {
            cycle(&mut m, 1);
        }
        m.add_speed(9);
        m.cycle_input(true, false, Vec::new());
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        assert_eq!(m.cycle_repeats(), 10);
        assert_eq!(m.batch.open_cycles.len(), MAX_BATCH_MOVES);
        assert_eq!(m.hold_label(), "g / recording");
        assert_eq!(replay(&mut m, false, 5), (0, vec![]));
        assert_eq!(m.batch.queue.len(), MAX_BATCH_MOVES * 2);
        assert_eq!(m.moves(), 0);
    }

    #[test]
    fn batch_replays_speeds_and_sounds_but_reports_only_its_final_landing() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            m.tick(0.0, &[], NONE, true, reduced, VIEW);
            m.add_speed(2);
            m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            assert_eq!(m.cycle_repeats(), 1);
            m.tick(0.0, &[Direction::Down], NONE, true, reduced, VIEW);
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            assert!(!m.moving());
            assert!(m.landings().is_empty());
            assert_eq!(m.batch.authored, 2);
            assert_eq!(m.hold_label(), "g / recorded 2");

            m.hold_input(false, false);
            let mut sounds = usize::from(m.tick(0.0, &[], NONE, true, reduced, VIEW));
            let mut landings = m.landings().to_vec();
            // Charging during replay belongs to the next live move, not the batch.
            m.add_speed(5);
            for _ in 0..3 {
                sounds += usize::from(m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW));
                landings.extend_from_slice(m.landings());
            }
            assert_eq!(m.cell, [3, -1]);
            assert_eq!(landings, [[3, -1]]);
            assert_eq!(sounds, 2);
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cycle_repeats(), 6);
            assert_eq!(m.hold_label(), "g / record");
            m.tick(0.0, &[Direction::Up], NONE, true, reduced, VIEW);
            m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.cell, [3, 5]);
            assert_eq!(m.moves(), 2);
        }
    }

    #[test]
    fn batch_uses_virtual_endpoints_for_collisions_and_preserves_blocked_charge() {
        let mut m = Motion::new(Terrain::blocks([[2, 0], [1, -1]]));
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        m.add_speed(8);
        tick(&mut m, 0.0, &[Direction::Right], NONE); // Clipped to [1, 0].
        assert_eq!(m.cycle_repeats(), 1);
        m.add_speed(2);
        tick(&mut m, 0.0, &[Direction::Down], NONE); // Blocked from virtual [1, 0].
        assert_eq!(m.cycle_repeats(), 3);
        tick(&mut m, 0.0, &[Direction::Up], NONE); // Travels to [1, 3].
        assert_eq!(m.cycle_repeats(), 1);
        assert_eq!(m.batch.queue.len(), 2);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        for _ in 0..3 {
            tick(&mut m, STEP_SECONDS, &[], NONE);
        }
        assert_eq!(m.cell, [1, 3]);
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn empty_cancelled_and_fully_blocked_batches_do_not_count() {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[], NONE);
        m.add_speed(8);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Left, Direction::Right], NONE);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cycle_repeats(), 9);
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn batch_records_diagonals_once_without_held_repeats_or_live_replay_input() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        let down = [false, false, true, true];
        tick(&mut m, 0.0, &[Direction::Right, Direction::Up], down);
        for _ in 0..100 {
            tick(&mut m, 0.1, &[], down);
        }
        assert_eq!(m.batch.queue.len(), 1);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], down);
        tick(&mut m, STEP_SECONDS, &[Direction::Down], down);
        for _ in 0..10 {
            tick(&mut m, 0.1, &[], down);
        }
        assert_eq!(m.cell, [1, 1]);
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn focus_loss_cancels_recording_and_the_unplayed_remainder() {
        for replay in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            if replay {
                m.hold_input(false, false);
                tick(&mut m, 0.0, &[], NONE);
            }
            assert!(!m.tick(0.0, &[], NONE, false, false, VIEW));
            assert!(m.landings().is_empty()); // Never promote an aborted intermediate segment.
            m.hold_input(true, false); // G was already held when focus returned.
            tick(&mut m, 0.0, &[], NONE);
            tick(&mut m, 0.2, &[], NONE);
            assert_eq!(m.cell, if replay { [1, 0] } else { [0, 0] });
            assert_eq!(m.moves(), u64::from(replay));
            assert_eq!(m.hold_label(), "g / record");
        }
    }

    #[test]
    fn recording_during_a_move_starts_from_that_moves_endpoint() {
        let mut m = Motion::new(Terrain::blocks([[1, 1]]));
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[Direction::Up], NONE); // Blocked from [1, 0].
        tick(&mut m, STEP_SECONDS, &[Direction::Down], NONE);
        assert_eq!(m.landings(), &[[1, 0]]); // The preceding live move still lands normally.
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [1, -1]);
        assert_eq!(m.moves(), 2); // Original move plus one batch.
    }

    #[test]
    fn batch_reduced_toggle_and_long_frames_do_not_duplicate_landings_or_count() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Up], NONE);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        let mut landings = Vec::new();
        // Toggle reduced motion mid-segment, then discard a long suspension.
        m.tick(0.01, &[], NONE, true, true, VIEW);
        landings.extend_from_slice(m.landings());
        m.tick(1.0, &[], NONE, true, true, VIEW);
        landings.extend_from_slice(m.landings());
        m.tick(STEP_SECONDS, &[], NONE, true, false, VIEW);
        landings.extend_from_slice(m.landings());
        assert_eq!(landings, [[1, 1]]);
        assert_eq!(m.cell, [1, 1]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn a_closed_path_still_counts_once_and_replay_cannot_be_overwritten() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        m.hold_input(false, false);
        tick(&mut m, 0.0, &[], NONE);
        m.hold_input(true, true);
        tick(&mut m, STEP_SECONDS, &[Direction::Up], NONE);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        tick(&mut m, 0.1, &[], NONE);
        assert_eq!(m.cell, [0, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn same_update_hold_press_direction_and_release_replays_the_tap() {
        let mut m = Motion::default();
        m.hold_input(false, true);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [1, 0]);
        assert_eq!(m.moves(), 1);
        assert_eq!(m.hold_label(), "g / record");
    }

    #[test]
    fn batch_queue_is_bounded_and_a_full_queue_does_not_consume_speed() {
        let mut m = Motion::default();
        m.hold_input(true, true);
        for _ in 0..MAX_BATCH_MOVES {
            tick(&mut m, 0.0, &[Direction::Right], NONE);
        }
        m.add_speed(2);
        tick(&mut m, 0.0, &[Direction::Up], NONE);
        assert_eq!(m.batch.queue.len(), MAX_BATCH_MOVES);
        assert_eq!(m.cycle_repeats(), 3);
        assert_eq!(m.hold_label(), "g / recorded 1024");
        assert_eq!(m.moves(), 0);
    }

    #[test]
    fn move_count_is_one_for_every_speed_cardinal_or_diagonal_and_motion_mode() {
        for reduced in [false, true] {
            for speed in 1..=9 {
                for presses in [
                    &[Direction::Left][..],
                    &[Direction::Down],
                    &[Direction::Up],
                    &[Direction::Right],
                    &[Direction::Right, Direction::Up],
                ] {
                    let mut m = Motion::default();
                    assert_eq!(m.moves(), 0);
                    m.add_speed(speed - 1);
                    m.tick(0.0, presses, NONE, true, reduced, VIEW);
                    assert_eq!(m.moves(), 1);
                    m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
                    assert_eq!(m.moves(), 1);
                    m.tick(0.1, &[], NONE, true, reduced, VIEW);
                    assert_eq!(m.moves(), 1);
                }
            }
        }
    }

    #[test]
    fn blocked_cancelled_and_speed_only_inputs_do_not_count_as_moves() {
        let mut m = Motion::new(Terrain::blocks([[1, 0], [0, 1]]));
        m.add_speed(8);
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.0, &[Direction::Right, Direction::Up], NONE);
        tick(&mut m, 0.0, &[Direction::Left, Direction::Right], NONE);
        tick(&mut m, 0.2, &[], NONE);
        assert_eq!(m.moves(), 0);
        assert_eq!(m.cycle_repeats(), 9);
        assert_eq!(m.cell, [0, 0]);
    }

    #[test]
    fn held_repeats_and_only_executed_pending_moves_are_counted() {
        let mut held = Motion::default();
        held.add_speed(8);
        let right = [false, false, false, true];
        tick(&mut held, 0.0, &[Direction::Right], right);
        for _ in 0..100 {
            tick(&mut held, 0.01, &[], right);
        }
        tick(&mut held, STEP_SECONDS, &[], NONE);
        assert!(held.moves() >= 4);
        assert_eq!(held.cell[0] as u64, held.moves() + 8);

        let mut pending = Motion::default();
        tick(&mut pending, 0.0, &[Direction::Right], NONE);
        tick(&mut pending, 0.02, &[Direction::Up], NONE);
        tick(&mut pending, 0.02, &[Direction::Down], NONE);
        assert_eq!(pending.moves(), 1);
        tick(&mut pending, 0.10, &[], NONE);
        tick(&mut pending, STEP_SECONDS, &[], NONE);
        assert_eq!(pending.cell, [1, -1]);
        assert_eq!(pending.moves(), 2);
    }

    #[test]
    fn sliding_clipped_and_settled_moves_are_not_double_counted() {
        let mut m = Motion::new(Terrain::blocks([[1, 0], [0, 3]]));
        m.add_speed(8);
        tick(&mut m, 0.0, &[Direction::Right, Direction::Up], NONE);
        assert_eq!(m.moves(), 1);
        m.tick(0.05, &[], NONE, true, true, VIEW);
        assert_eq!(m.moves(), 1);
        m.tick(0.05, &[], NONE, false, true, VIEW);
        assert_eq!(m.cell, [0, 2]);
        assert_eq!(m.moves(), 1);
        m.tick(1.0, &[], NONE, true, false, VIEW);
        assert_eq!(m.moves(), 1);
    }

    #[test]
    fn adding_up_while_holding_right_against_a_wall_slides_up() {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        let right = [false, false, false, true];
        tick(&mut m, 0.0, &[Direction::Right], right);
        assert!(!m.moving());
        m.add_speed(3);
        let both = [false, false, true, true];
        tick(&mut m, 0.0, &[Direction::Up], both);
        assert!(m.moving());
        assert_eq!(m.cycle_repeats(), 1);
        assert_eq!(m.step.as_ref().unwrap().delta, [0, 4]);
        tick(&mut m, STEP_SECONDS * 0.5, &[], both);
        let pose = m.pose(false);
        assert_eq!(pose.ground.x, 0.0);
        assert_eq!(pose.face.x, 0.0);
        assert!(pose.face.y > 0.0);
        tick(&mut m, STEP_SECONDS * 0.5, &[], NONE);
        assert_eq!(m.cell, [0, 4]);
        assert_eq!(m.landings(), &[[0, 4]]);
    }

    #[test]
    fn held_diagonal_resumes_both_axes_after_sliding_past_a_wall() {
        let mut m = Motion::new(Terrain::blocks([[1, 0]]));
        let both = [false, false, true, true];
        tick(&mut m, 0.0, &[Direction::Right, Direction::Up], both);
        tick(&mut m, STEP_SECONDS, &[], both);
        assert_eq!(m.cell, [0, 1]);
        tick(&mut m, 0.141, &[], both);
        assert_eq!(m.step.as_ref().unwrap().delta, [1, 1]);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [1, 2]);
    }

    #[test]
    fn terrain_clips_boosts_and_fully_blocked_attempts_preserve_charge() {
        let mut m = Motion::new(Terrain::blocks([[3, 0]]));
        m.add_speed(8);
        assert!(!tick(&mut m, 0.0, &[Direction::Right], NONE));
        assert_eq!(m.cycle_repeats(), 1);
        assert_eq!(m.step.as_ref().unwrap().delta, [2, 0]);
        assert!(tick(&mut m, STEP_SECONDS, &[], NONE));
        assert_eq!(m.cell, [2, 0]);
        assert_eq!(m.landings(), &[[2, 0]]);
        m.add_speed(5);
        assert!(!tick(&mut m, 0.0, &[Direction::Right], NONE));
        assert_eq!(m.cycle_repeats(), 6);
        assert_eq!(m.cell, [2, 0]);
        assert!(!m.moving());
        assert!(m.landings().is_empty());

        let mut diagonal = Motion::new(Terrain::blocks([[2, 1]]));
        diagonal.add_speed(8);
        tick(&mut diagonal, 0.0, &[Direction::Right, Direction::Up], NONE);
        tick(&mut diagonal, STEP_SECONDS, &[], NONE);
        assert_eq!(diagonal.cell, [1, 1]);
    }

    #[test]
    fn landings_are_endpoints_only_and_reduced_motion_emits_once() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.add_speed(3);
            m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            if reduced {
                assert_eq!(m.landings(), &[[4, 0]]);
                assert_eq!(m.position_cell(), [4, 0]);
            } else {
                assert!(m.landings().is_empty());
            }
            m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
            assert_eq!(m.cell, [4, 0]);
            if reduced {
                assert!(m.landings().is_empty());
            } else {
                assert_eq!(m.landings(), &[[4, 0]]);
            }
            m.tick(0.1, &[], NONE, true, reduced, VIEW);
            assert!(m.landings().is_empty());
        }
    }

    #[test]
    fn midstep_reduced_toggle_and_chaining_preserve_exact_landing_events() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.tick(STEP_SECONDS, &[Direction::Up], NONE, true, true, VIEW);
        assert_eq!(m.landings(), &[[1, 0], [1, 1]]);
        assert_eq!(m.position_cell(), [1, 1]);
        m.tick(STEP_SECONDS, &[], NONE, true, false, VIEW);
        assert_eq!(m.cell, [1, 1]);
        assert!(m.landings().is_empty());
    }

    #[test]
    fn counter_accumulates_to_999_and_excess_charging_never_wraps() {
        let mut m = Motion::default();
        assert_eq!(m.cycle_repeats(), 1);
        m.add_speed(1);
        assert_eq!(m.cycle_repeats(), 2);
        m.add_speed(3);
        assert_eq!(m.cycle_repeats(), 5);
        m.add_speed(5);
        assert_eq!(m.cycle_repeats(), 10);
        m.add_speed(255);
        assert_eq!(m.cycle_repeats(), 265);
        m.add_speed(733);
        assert_eq!(m.cycle_repeats(), 998);
        m.add_speed(1);
        assert_eq!(m.cycle_repeats(), MAX_COUNTER);
        m.add_speed(u32::MAX);
        assert_eq!(m.cycle_repeats(), MAX_COUNTER);
        m.add_speed(5);
        assert_eq!(m.cycle_repeats(), MAX_COUNTER);
    }

    #[test]
    fn capped_moves_keep_exact_integer_landings_and_bounded_render_coordinates() {
        for reduced in [false, true] {
            for charge in [16, 301, MAX_COUNTER, 16_777_217, u32::MAX] {
                let distance = charge.min(MAX_COUNTER);
                for direction in [
                    Direction::Left,
                    Direction::Down,
                    Direction::Up,
                    Direction::Right,
                ] {
                    let mut m = Motion {
                        cell: [i64::MAX - 2, i64::MIN + 2],
                        ..default()
                    };
                    let from = m.cell;
                    let axis = direction.delta();
                    let expected = offset(
                        from,
                        [
                            axis.x as i64 * i64::from(distance),
                            axis.y as i64 * i64::from(distance),
                        ],
                    );
                    m.add_speed(charge - 1);
                    m.tick(0.0, &[direction], NONE, true, reduced, VIEW);
                    assert_eq!(m.cycle_repeats(), 1);
                    if reduced {
                        assert_eq!(m.position_cell(), expected);
                    }
                    let duration = m.step_seconds();
                    for _ in 0..2 {
                        advance_frames(&mut m, duration * 0.5, reduced, VIEW);
                        let pose = m.pose(reduced);
                        assert!(pose.ground.is_finite() && pose.camera.is_finite());
                        assert!((pose.ground - pose.camera).abs().cmple(VIEW).all());
                    }
                    assert_eq!(m.cell, expected);
                    assert_eq!(m.moves(), 1);
                    assert!(!m.moving());
                }
            }
        }
    }

    #[test]
    fn recordings_capture_capped_distances_and_cycle_counts_not_just_display_values() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            m.add_speed(u32::MAX);
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            assert_eq!(m.cycle_repeats(), 1);
            assert!(matches!(
                m.batch.queue[0],
                RecordedAction::Move(RecordedMove {
                    halves: MAX_CHARGE_HALVES,
                    ..
                })
            ));
            assert_eq!(
                replay(&mut m, reduced, 2).1,
                vec![[i64::from(MAX_COUNTER), 0]]
            );
            assert_eq!(m.moves(), 1);

            let mut m = Motion::default();
            m.hold_input(true, true);
            tick(&mut m, 0.0, &[], NONE);
            cycle(&mut m, u32::MAX);
            assert!(matches!(
                m.batch.queue[0],
                RecordedAction::Open {
                    times: MAX_COUNTER,
                    ..
                }
            ));
            tick(&mut m, 0.0, &[Direction::Up], NONE);
            close(&mut m);
            assert_eq!(
                replay(&mut m, reduced, MAX_COUNTER as usize + 1).1,
                vec![[0, i64::from(MAX_COUNTER)]]
            );
            assert_eq!(m.moves(), 1);
            assert_eq!(m.cycle_repeats(), 1);
        }
    }

    #[test]
    fn recorded_boosts_beyond_255_keep_their_full_distance_and_one_move_count() {
        for reduced in [false, true] {
            let mut m = Motion::default();
            m.hold_input(true, true);
            m.add_speed(300);
            m.tick(0.0, &[Direction::Right], NONE, true, reduced, VIEW);
            assert_eq!(m.cycle_repeats(), 1);
            m.add_speed(19);
            m.tick(0.0, &[Direction::Up], NONE, true, reduced, VIEW);
            assert_eq!(m.cell, [0, 0]);
            assert_eq!(m.moves(), 0);
            m.hold_input(false, false);
            m.tick(0.0, &[], NONE, true, reduced, VIEW);
            assert!(
                m.landings().is_empty(),
                "intermediate boosted segments cannot complete missions"
            );
            for _ in 0..3 {
                let remaining = m.remaining_seconds();
                advance_frames(&mut m, remaining, reduced, VIEW);
            }
            assert_eq!(m.cell, [301, 20]);
            assert_eq!(m.moves(), 1);
            assert!(!m.replaying());
        }
    }

    #[test]
    fn speed_scales_every_button_combination_and_only_real_moves_consume_it() {
        for reduced in [false, true] {
            for mask in 0..16 {
                let down: [bool; 4] = std::array::from_fn(|i| mask & (1 << i) != 0);
                let expected = [
                    (i64::from(down[3]) - i64::from(down[0])) * 9,
                    (i64::from(down[2]) - i64::from(down[1])) * 9,
                ];
                let presses: Vec<_> = Direction::ALL
                    .into_iter()
                    .filter(|d| down[d.index()])
                    .collect();
                let mut m = Motion::default();
                m.add_speed(8);
                m.tick(0.0, &presses, down, true, reduced, VIEW);
                assert_eq!(m.cycle_repeats(), if expected == [0, 0] { 9 } else { 1 });
                m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
                assert_eq!(m.cell, expected, "mask {mask}, reduced={reduced}");
                assert!(!m.moving());
            }
        }
    }

    #[test]
    fn speed_charged_mid_move_is_saved_for_the_next_move() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.05, &[], NONE);
        m.add_speed(3);
        assert!(tick(&mut m, 0.09, &[], NONE));
        assert_eq!(m.cell, [1, 0]);
        assert_eq!(m.cycle_repeats(), 4);
        tick(&mut m, 0.0, &[Direction::Up], NONE);
        assert_eq!(m.cycle_repeats(), 1);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [1, 4]);
    }

    #[test]
    fn queued_and_automatic_moves_consume_speed_once_at_takeoff() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        tick(&mut m, 0.03, &[Direction::Up], NONE);
        m.add_speed(5);
        tick(&mut m, 0.11, &[], NONE);
        assert_eq!(m.cell, [1, 0]);
        assert_eq!(m.cycle_repeats(), 1);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [1, 6]);

        let mut m = Motion::default();
        let held = [false, false, false, true];
        m.add_speed(5);
        tick(&mut m, 0.0, &[Direction::Right], held);
        tick(&mut m, STEP_SECONDS, &[], held);
        assert_eq!(m.cell, [6, 0]);
        tick(&mut m, 0.141, &[], held);
        assert!(m.moving());
        assert_eq!(m.cycle_repeats(), 1);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [7, 0]);
    }

    #[test]
    fn speed_changes_distance_not_pose_amplitude_or_arrival_count() {
        let down = [false, false, true, true];
        let mut normal = Motion::default();
        let mut fast = Motion::default();
        fast.add_speed(8);
        for m in [&mut normal, &mut fast] {
            assert!(!tick(m, 0.0, &[Direction::Up, Direction::Right], down));
            assert!(!tick(m, STEP_SECONDS * 0.5, &[], down));
        }
        let a = normal.pose(false);
        let b = fast.pose(false);
        assert_eq!(b.ground, a.ground * 9.0);
        assert_eq!(b.face, a.face);
        assert!(tick(&mut fast, STEP_SECONDS * 0.5, &[], NONE));
        assert!(!tick(&mut fast, 0.2, &[], NONE));
        assert_eq!(fast.cell, [9, 9]);
    }

    #[test]
    fn focus_loss_does_not_discard_speed_charged_for_a_future_move() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        m.add_speed(3);
        assert!(!m.tick(0.05, &[], NONE, false, false, VIEW));
        assert_eq!(m.cell, [1, 0]);
        assert_eq!(m.cycle_repeats(), 4);
        m.tick(0.0, &[], NONE, true, false, VIEW);
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [-3, 0]);
        assert_eq!(m.cycle_repeats(), 1);
    }

    #[test]
    fn vim_directions_move_exactly_one_cell_and_release_does_not_cancel() {
        for d in Direction::ALL {
            let mut m = Motion::default();
            tick(&mut m, 0.0, &[d], NONE);
            assert!(!tick(&mut m, 0.07, &[], NONE));
            assert!(tick(&mut m, 0.07, &[], NONE));
            assert!(!m.moving());
            assert_eq!(m.cell, [d.delta().x as i64, d.delta().y as i64]);
            tick(&mut m, 0.2, &[], NONE);
            assert!(!m.moving());
        }
    }

    #[test]
    fn all_sixteen_button_sets_resolve_both_axes_independently() {
        for reduced in [false, true] {
            for mask in 0..16 {
                let down = std::array::from_fn(|i| mask & (1 << i) != 0);
                let expected = [
                    i64::from(down[3]) - i64::from(down[0]),
                    i64::from(down[2]) - i64::from(down[1]),
                ];
                let mut presses: Vec<_> = Direction::ALL
                    .into_iter()
                    .filter(|d| down[d.index()])
                    .collect();
                for _ in 0..2 {
                    let mut m = Motion::default();
                    let arrived = m.tick(0.0, &presses, down, true, reduced, VIEW);
                    assert_eq!(m.moving(), expected != [0, 0], "mask {mask}");
                    assert_eq!(arrived, reduced && expected != [0, 0]);
                    let pose = m.pose(reduced);
                    assert!(pose.camera.is_finite() && pose.face.is_finite());
                    if reduced {
                        assert_eq!(
                            pose.ground,
                            Vec2::new(expected[0] as f32, expected[1] as f32) * CELL
                        );
                    }
                    m.tick(STEP_SECONDS, &[], NONE, true, reduced, VIEW);
                    assert_eq!(m.cell, expected, "mask {mask}");
                    assert!(!m.moving());
                    presses.reverse(); // Identical result regardless of press order.
                }
            }
        }
    }

    #[test]
    fn opposite_pairs_and_all_four_buttons_never_repeat_or_sound() {
        for down in [
            [true, false, false, true],
            [false, true, true, false],
            [true; 4],
        ] {
            let presses: Vec<_> = Direction::ALL
                .into_iter()
                .filter(|d| down[d.index()])
                .collect();
            let mut m = Motion::default();
            assert!(!tick(&mut m, 0.0, &presses, down));
            for _ in 0..100 {
                assert!(!tick(&mut m, 0.02, &[], down));
                assert_eq!(m.cell, [0, 0]);
                assert!(!m.moving());
            }
        }
    }

    #[test]
    fn cancellation_drops_pending_motion_and_releasing_opposite_resumes() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Left], [true, false, false, false]);
        tick(
            &mut m,
            0.02,
            &[Direction::Right],
            [true, false, false, true],
        );
        tick(&mut m, 0.12, &[], [true, false, false, true]);
        assert_eq!(m.cell, [-1, 0]); // Finish the already-started shuffle, not a new one.
        assert!(!m.moving());
        tick(&mut m, 0.2, &[], [true, false, false, true]);
        assert_eq!(m.cell, [-1, 0]);
        assert!(!m.moving());
        tick(&mut m, 0.0, &[], [true, false, false, false]);
        assert!(m.moving()); // Releasing the opposite key resumes without a fresh press.
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [-2, 0]);
    }

    #[test]
    fn releasing_a_diagonal_component_before_boundary_does_not_queue_that_axis() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Left], [true, false, false, false]);
        tick(&mut m, 0.02, &[Direction::Up], [true, false, true, false]);
        tick(&mut m, 0.02, &[], [true, false, false, false]);
        tick(&mut m, 0.10, &[], [true, false, false, false]);
        assert_eq!(m.step.as_ref().unwrap().delta, [-1, 0]);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [-2, 0]);
    }

    #[test]
    fn diagonal_animation_tracks_both_axes_and_camera_with_one_arrival() {
        let mut m = Motion {
            camera: Vec2::new(240.0, -160.0),
            ..default()
        };
        let down = [true, false, true, false];
        assert!(!tick(&mut m, 0.0, &[Direction::Left, Direction::Up], down));
        assert!(!tick(&mut m, STEP_SECONDS * 0.5, &[], down));
        let pose = m.pose(false);
        assert!((pose.ground - Vec2::new(-40.0, 40.0)).length() < 0.01);
        assert!((pose.camera - Vec2::new(200.0, -120.0)).length() < 0.01);
        assert!(pose.face.x < 0.0 && pose.face.y > 0.0);
        assert!(tick(&mut m, STEP_SECONDS * 0.5, &[], NONE));
        assert_eq!(m.cell, [-1, 1]);
        assert!(!tick(&mut m, 0.2, &[], NONE));
    }

    #[test]
    fn held_diagonal_repeats_one_cell_on_each_axis_per_step() {
        let mut m = Motion::default();
        let down = [false, true, false, true];
        tick(&mut m, 0.0, &[Direction::Down, Direction::Right], down);
        for _ in 0..100 {
            tick(&mut m, 0.01, &[], down);
        }
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert!(m.cell[0] >= 4);
        assert_eq!(m.cell[0], -m.cell[1]);
        assert!(!m.moving());
    }

    #[test]
    fn newest_pending_tap_replaces_older_taps_even_after_release() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Left], NONE);
        tick(&mut m, 0.04, &[Direction::Up], NONE);
        tick(&mut m, 0.04, &[Direction::Right], NONE);
        tick(&mut m, 0.06, &[], NONE);
        assert_eq!(m.cell, [-1, 0]);
        tick(&mut m, STEP_SECONDS, &[], NONE);
        assert_eq!(m.cell, [0, 0]);
        assert!(!m.moving());
    }

    #[test]
    fn held_repeat_has_initial_delay_then_quiet_cadence() {
        let mut m = Motion::default();
        let held = [false, false, false, true];
        tick(&mut m, 0.0, &[Direction::Right], held);
        tick(&mut m, 0.14, &[], held);
        tick(&mut m, 0.13, &[], held);
        assert!(!m.moving());
        tick(&mut m, 0.011, &[], held);
        assert!(m.moving());
        tick(&mut m, 0.14, &[], held);
        assert_eq!(m.cell, [2, 0]);
        tick(&mut m, 0.061, &[], held);
        assert!(m.moving());
        tick(&mut m, 0.14, &[], NONE);
        assert_eq!(m.cell, [3, 0]);
        assert!(!m.moving());
    }

    #[test]
    fn staggered_presses_combine_and_releasing_an_axis_updates_pending_movement() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Left], [true, false, false, false]);
        tick(&mut m, 0.01, &[Direction::Up], [true, false, true, false]);
        tick(&mut m, 0.13, &[], [true, false, true, false]);
        assert_eq!(m.step.as_ref().unwrap().delta, [-1, 1]);
        tick(&mut m, 0.14, &[], [true, false, false, false]);
        assert_eq!(m.cell, [-2, 1]);
        assert_eq!(m.step.as_ref().unwrap().delta, [-1, 0]);
        tick(&mut m, 0.14, &[], NONE);
        assert_eq!(m.cell, [-3, 1]);
        assert!(!m.moving());
    }

    #[test]
    fn focus_loss_settles_silently_and_requires_fresh_press() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Left], [true; 4]);
        tick(&mut m, 0.05, &[Direction::Up], [true; 4]);
        assert!(!m.tick(0.01, &[], NONE, false, false, VIEW));
        assert_eq!(m.cell, [-1, 0]);
        assert!(!m.moving());
        assert!(!m.tick(0.01, &[], [true; 4], true, false, VIEW));
        tick(&mut m, 0.2, &[], [true; 4]);
        assert!(!m.moving());
    }

    #[test]
    fn long_frame_never_catches_up_or_plays_stale_sound() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], [true; 4]);
        assert!(!tick(&mut m, 30.0, &[], [true; 4]));
        assert_eq!(m.cell, [1, 0]);
        assert!(!m.moving());
        tick(&mut m, 0.01, &[], NONE);
        assert!(!m.moving());
    }

    #[test]
    fn long_frame_admits_fresh_taps_and_holds_without_advancing_them() {
        for held in [false, true] {
            for busy in [false, true] {
                let mut m = Motion::default();
                if busy {
                    tick(&mut m, 0.0, &[Direction::Up], NONE);
                    tick(&mut m, 0.02, &[Direction::Left], NONE);
                }
                let down = [false, false, false, held];
                assert!(!tick(&mut m, 0.251, &[Direction::Right], down));
                assert_eq!(m.cell, [0, i64::from(busy)]);
                let step = m.step.as_ref().unwrap();
                assert_eq!(step.delta, [1, 0]);
                assert_eq!(step.elapsed, 0.0);
                assert!(tick(&mut m, 0.14, &[], down));
                assert_eq!(m.cell, [1, i64::from(busy)]);
                tick(&mut m, 0.141, &[], down);
                assert_eq!(m.moving(), held);
            }
        }
    }

    #[test]
    fn focus_restoration_admits_a_fresh_edge_but_not_old_held_keys() {
        let mut m = Motion::default();
        m.tick(0.01, &[], NONE, false, false, VIEW);
        assert!(!m.tick(
            0.8,
            &[Direction::Right],
            [false, false, false, true],
            true,
            false,
            VIEW
        ));
        assert_eq!(m.step.as_ref().unwrap().elapsed, 0.0);
        assert!(tick(&mut m, STEP_SECONDS, &[], NONE));
        assert_eq!(m.cell, [1, 0]);
        assert!(!m.moving());
    }

    #[test]
    fn reduced_motion_is_instant_but_retains_logical_step_timing() {
        let mut m = Motion::default();
        assert!(m.tick(
            0.0,
            &[Direction::Up],
            [false, false, true, false],
            true,
            true,
            VIEW
        ));
        let pose = m.pose(true);
        assert_eq!(pose.ground, Vec2::Y * CELL);
        assert_eq!(pose.face, Vec2::ZERO);
        assert_eq!(pose.eye_height, 1.0);
        assert!(m.moving());
        assert!(!m.tick(0.14, &[], NONE, true, true, VIEW));
        assert_eq!(m.cell, [0, 1]);
    }

    #[test]
    fn reducing_motion_midstep_does_not_rewind_or_double_sound() {
        let mut m = Motion::default();
        tick(&mut m, 0.0, &[Direction::Right], NONE);
        assert!(m.tick(0.05, &[], NONE, true, true, VIEW));
        assert_eq!(m.pose(false).ground, Vec2::X * CELL);
        assert!(!tick(&mut m, 0.1, &[], NONE));
        assert_eq!(m.cell, [1, 0]);
    }

    #[test]
    fn floating_origin_stays_stable_at_extreme_logical_coordinates() {
        let mut m = Motion {
            cell: [i64::MAX, i64::MIN],
            ..default()
        };
        for _ in 0..100 {
            tick(&mut m, 0.0, &[Direction::Right], NONE);
            tick(&mut m, STEP_SECONDS, &[], NONE);
            let pose = m.pose(false);
            assert!(pose.camera.is_finite());
            assert!(pose.camera.x.abs() <= VIEW.x * 0.25 + 1.0);
            assert_eq!(pose.ground, Vec2::ZERO);
        }
    }

    #[test]
    fn camera_and_creature_finish_together_across_all_boundaries() {
        for speed in [1, 9] {
            for mask in 1..16 {
                let down = std::array::from_fn(|i| mask & (1 << i) != 0);
                let delta = axes(down);
                if delta == Vec2::ZERO {
                    continue;
                }
                let presses: Vec<_> = Direction::ALL
                    .into_iter()
                    .filter(|d| down[d.index()])
                    .collect();
                let mut m = Motion::default();
                for _ in 0..12 {
                    m.add_speed(speed - 1);
                    tick(&mut m, 0.0, &presses, NONE);
                    let step = m.step.as_ref().unwrap();
                    let final_screen = -step.camera_end;
                    assert!(final_screen.x.abs() <= VIEW.x * 0.25 + 0.01);
                    assert!(final_screen.y.abs() <= VIEW.y * 0.25 + 0.01);
                    tick(&mut m, STEP_SECONDS, &[], NONE);
                    let screen = m.pose(false).ground - m.pose(false).camera;
                    assert!((screen - final_screen).length() < 0.01);
                    // Every origin rebase is exactly a whole cell, preserving the grid phase.
                    assert!((m.camera + final_screen).length() < 0.01);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "pen_motion_tests.rs"]
mod pen_tests;
