//! Diagnostic sampler shared by frozen replay and the opt-in live trial.
use super::{DIRECTIONS, Paths};
use crate::world::{Cell, offset};
use bevy::prelude::*;

// Keep the replay/live trial's fixed bank size. Wider windows use the reference sampler.
const MAX_COLUMNS: i64 = 123;
const MAX_ROWS: i64 = 89;
const MAX_Q: usize = (MAX_COLUMNS * MAX_ROWS) as usize;
const BANK_BYTES: usize = 4 * MAX_Q;
const MIN_REUSE: usize = 512;
type Trace = Vec<(Vec2, Vec2)>;
type Fault = &'static str;
const OUTSIDE_TRIAL_WINDOW: Fault = "sampling window exceeds the trial limit";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    origin: Cell,
    bounds: [i32; 4],
    size: [usize; 2],
}
impl Window {
    fn new(origin: Cell, [x0, x1, y0, y1]: [i32; 4]) -> Result<Self, Fault> {
        let size = [
            i64::from(x1) - i64::from(x0) + 1,
            i64::from(y1) - i64::from(y0) + 1,
        ];
        if size[0] < 1 || size[1] < 1 {
            return Err("invalid sampling bounds");
        }
        if size[0] > MAX_COLUMNS || size[1] > MAX_ROWS {
            return Err(OUTSIDE_TRIAL_WINDOW);
        }
        Ok(Self {
            origin,
            bounds: [x0, x1, y0, y1],
            size: size.map(|n| n as usize),
        })
    }
    fn q(self) -> usize {
        self.size[0] * self.size[1]
    }
    fn low(self) -> Cell {
        offset(
            self.origin,
            [i64::from(self.bounds[0]), i64::from(self.bounds[2])],
        )
    }
    fn intersection(self, old: Self) -> Option<Overlap> {
        let current_low = self.low();
        let previous_low = old.low();
        let (mut start, mut end, mut shift) = ([0; 2], [0; 2], [0; 2]);
        for axis in 0..2 {
            let d = current_low[axis].wrapping_sub(previous_low[axis]);
            if d <= -(self.size[axis] as i64) || d >= old.size[axis] as i64 {
                return None;
            }
            shift[axis] = d as isize;
            start[axis] = (-d).max(0) as usize;
            end[axis] = (old.size[axis] as i64 - d).min(self.size[axis] as i64) as usize;
        }
        Some(Overlap {
            start,
            end,
            shift,
            old_stride: old.size[1],
        })
    }
}
#[derive(Clone, Copy)]
struct Overlap {
    start: [usize; 2],
    end: [usize; 2],
    shift: [isize; 2],
    old_stride: usize,
}
impl Overlap {
    fn count(self) -> usize {
        (self.end[0] - self.start[0]) * (self.end[1] - self.start[1])
    }
    fn old_index(self, x: usize, y: usize) -> Option<usize> {
        (x >= self.start[0] && x < self.end[0] && y >= self.start[1] && y < self.end[1]).then(
            || {
                x.wrapping_add_signed(self.shift[0]) * self.old_stride
                    + y.wrapping_add_signed(self.shift[1])
            },
        )
    }
}

fn phases(ink: &Paths) -> impl Iterator<Item = ([u8; 2], &Paths)> {
    std::iter::once(([0, 0], ink)).chain(ink.shifted.iter().map(|(&phase, ink)| (phase, &**ink)))
}
const STAMPED_HISTORY: Fault = "explicit pen-on dots require reference sampler";

fn order(ink: &Paths) -> Result<[u8; 4], Fault> {
    // The opt-in experiment has fixed lattice-only output/storage caps. Reject
    // newer off-grid stamps instead of silently omitting them or growing caps.
    if phases(ink).any(|(_, path)| !path.fragments.is_empty()) {
        return Err("erased fragments require reference sampler");
    }
    if phases(ink).any(|(_, path)| !path.dots.is_empty()) {
        return Err(STAMPED_HISTORY);
    }
    let mut order = [255; 4];
    for (slot, ([x, y], path)) in phases(ink).enumerate() {
        if slot >= order.len()
            || x > 1
            || y > 1
            || (slot > 0 && ([x, y] == [0, 0] || !path.shifted.is_empty()))
        {
            return Err("unsupported phase layout");
        }
        order[slot] = 2 * y + x;
    }
    Ok(order)
}
fn reserve<T>(slots: usize) -> Result<Vec<T>, Fault> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(slots)
        .map_err(|_| "allocation failed")?;
    if output.capacity() != slots {
        return Err("allocation capacity exceeds requested layout");
    }
    Ok(output)
}
fn output(ink: &Paths, window: Window) -> Result<Trace, Fault> {
    order(ink)?;
    let q = window.q();
    let pairs = phases(ink)
        .map(|(_, p)| (4 * q).min(p.edges.len()) + 2 * (4 * q).min(p.tips.len()))
        .sum::<usize>();
    let [left, right, bottom, top] = window.bounds;
    // Zero is admitted only if its unique wrapping displacement lies in the rectangle.
    let zero = window.origin.map(i64::wrapping_neg);
    let spawn = !ink.hide_spawn
        && (i64::from(left)..=i64::from(right)).contains(&zero[0])
        && (i64::from(bottom)..=i64::from(top)).contains(&zero[1]);
    reserve((pairs + usize::from(spawn)).min(32 * q + 1))
}
fn emit(out: &mut Trace, a: Vec2, b: Vec2, shifted: bool, shift: Vec2) -> Result<(), Fault> {
    if shifted && a == b {
        return Ok(());
    }
    if out.len() == out.capacity() {
        return Err("bounded output overflow");
    }
    out.push(if shifted {
        (a + shift, b + shift)
    } else {
        (a, b)
    });
    Ok(())
}

struct Banks<'a> {
    previous: Option<(Overlap, &'a [u8])>,
    current: &'a mut [u8],
}
fn sample<const CACHED: bool>(
    ink: &Paths,
    window: Window,
    banks: Option<Banks<'_>>,
) -> Result<Trace, Fault> {
    let mut out = output(ink, window)?;
    let (previous, mut current) = if CACHED {
        let banks = banks.ok_or("missing classification banks")?;
        (banks.previous, Some(banks.current))
    } else {
        (None, None)
    };
    for (slot, (phase, path)) in phases(ink).enumerate() {
        let [left, _, bottom, _] = window.bounds;
        let [columns, rows] = window.size;
        let shift = Vec2::new(f32::from(phase[0]), f32::from(phase[1])) * 0.5;
        let shifted = slot != 0;
        let edges = !path.edges.is_empty();
        let tips = !path.tips.is_empty();
        let base = slot * MAX_Q;
        for x in 0..columns {
            for y in 0..rows {
                let local = [i64::from(left) + x as i64, i64::from(bottom) + y as i64];
                let a = offset(window.origin, local);
                let point = Vec2::new(local[0] as f32, local[1] as f32);
                if !shifted && a == [0, 0] && !ink.hide_spawn {
                    emit(&mut out, point, point, false, shift)?;
                }
                let old = previous
                    .and_then(|(overlap, bank)| overlap.old_index(x, y).map(|n| bank[base + n]));
                let mut codes = 0;
                for (d, direction) in DIRECTIONS.into_iter().enumerate() {
                    let bits = 2 * d;
                    let mut fractions = None;
                    let code = if let Some(old) = old {
                        (old >> bits) & 3
                    } else {
                        let edge = (a, offset(a, direction));
                        if edges && path.edges.contains(&edge) {
                            1
                        } else {
                            if tips {
                                fractions = path.tips.get(&edge);
                            }
                            u8::from(fractions.is_some()) * 2
                        }
                    };
                    if CACHED {
                        codes |= code << bits;
                    }
                    if code == 0 {
                        continue;
                    }
                    let delta = Vec2::new(direction[0] as f32, direction[1] as f32);
                    match code {
                        1 => emit(&mut out, point, point + delta, shifted, shift)?,
                        2 => {
                            let fractions = fractions
                                .or_else(|| path.tips.get(&(a, offset(a, direction))))
                                .ok_or("cached tip missing")?;
                            if fractions[0] > 0.0 {
                                emit(
                                    &mut out,
                                    point,
                                    point + delta * fractions[0],
                                    shifted,
                                    shift,
                                )?;
                            }
                            if fractions[1] > 0.0 {
                                emit(
                                    &mut out,
                                    point + delta * (1.0 - fractions[1]),
                                    point + delta,
                                    shifted,
                                    shift,
                                )?;
                            }
                        }
                        _ => return Err("invalid direction classification"),
                    }
                }
                if let Some(current) = current.as_deref_mut() {
                    current[base + x * rows + y] = codes;
                }
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Previous {
    window: Window,
    attempt: u64,
    revision: u64,
    order: [u8; 4],
    len: usize,
}
#[derive(Default)]
struct Cache {
    banks: Vec<u8>,
    upper_is_old: bool,
    previous: Option<Previous>,
}
const _: () = assert!(size_of::<(Vec2, Vec2)>() == 16);
const _: () = assert!(2 * BANK_BYTES == 87_576);
const _: () = assert!(size_of::<Cache>() <= 1024);
impl Cache {
    fn candidate(
        &mut self,
        ink: &Paths,
        window: Window,
        attempt: u64,
        follow: bool,
        builds: &mut u64,
        hits: &mut u64,
    ) -> Result<Trace, Fault> {
        let order = order(ink)?;
        let revision = ink.revision();
        let overlap = self
            .previous
            .filter(|old| {
                follow
                    && old.attempt == attempt
                    && old.revision == revision
                    && old.order == order
                    && old.len >= MIN_REUSE
                    && window.q() >= MIN_REUSE
            })
            .and_then(|old| window.intersection(old.window))
            .filter(|r| r.count() >= window.q().div_ceil(2));
        let out = if let Some(overlap) = overlap {
            let warm = !self.banks.is_empty();
            if !warm {
                self.banks = reserve(2 * BANK_BYTES)?;
                self.banks.resize(2 * BANK_BYTES, 0);
                *builds += 1;
            } else {
                *hits += 1;
            }
            let (lower, upper) = self.banks.split_at_mut(BANK_BYTES);
            let (old, current) = if self.upper_is_old {
                (upper, lower)
            } else {
                (lower, upper)
            };
            let out = sample::<true>(
                ink,
                window,
                Some(Banks {
                    previous: warm.then_some((overlap, &*old)),
                    current,
                }),
            )?;
            self.upper_is_old = !self.upper_is_old;
            out
        } else {
            self.banks = Vec::new();
            sample::<false>(ink, window, None)?
        };
        if out.len() < MIN_REUSE {
            self.banks = Vec::new();
        }
        self.previous = follow.then_some(Previous {
            window,
            attempt,
            revision,
            order,
            len: out.len(),
        });
        Ok(out)
    }
}

#[cfg(feature = "sampler-live")]
#[derive(Default)]
pub(crate) struct Live {
    cache: Cache,
    enabled: bool,
    follow: bool,
    fault: Option<Fault>,
    references: u64,
    candidates: u64,
    builds: u64,
    hits: u64,
    releases: u64,
    max_output_bytes: usize,
}

#[cfg(feature = "sampler-live")]
const _: () = assert!(size_of::<Live>() <= 1024);

#[cfg(feature = "sampler-live")]
impl Live {
    pub(crate) fn frame(&mut self, follow: bool, attempt: u64, revision: u64) {
        #[cfg(target_arch = "wasm32")]
        self.set_enabled(LIVE_ENABLED.get());
        self.follow = follow;
        if self
            .cache
            .previous
            .is_some_and(|old| !follow || old.attempt != attempt || old.revision != revision)
        {
            self.release();
        }
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            if !enabled {
                self.release();
                self.fault = None;
            }
        }
    }

    fn release(&mut self) {
        self.releases += u64::from(!self.cache.banks.is_empty());
        self.cache = Cache::default();
    }

    pub(crate) fn sample(
        &mut self,
        ink: &Paths,
        origin: Cell,
        bounds: [i32; 4],
        attempt: u64,
    ) -> Trace {
        if self.enabled && self.follow && self.fault.is_none() {
            self.candidates += 1;
            let warm = !self.cache.banks.is_empty();
            match Window::new(origin, bounds).and_then(|window| {
                self.cache
                    .candidate(ink, window, attempt, true, &mut self.builds, &mut self.hits)
            }) {
                Ok(out) => {
                    self.releases += u64::from(warm && self.cache.banks.is_empty());
                    self.max_output_bytes = self
                        .max_output_bytes
                        .max(out.capacity() * size_of::<(Vec2, Vec2)>());
                    return out;
                }
                Err(OUTSIDE_TRIAL_WINDOW) => self.release(),
                Err(fault) => {
                    // Candidate output has unwound. Release both banks before
                    // allocating the reference output, and quarantine this arm
                    // until explicitly disabled. Do not change mesh admission.
                    self.release();
                    self.fault = Some(fault);
                }
            }
        }
        self.references += 1;
        ink.segments(origin, bounds)
    }

    #[cfg(any(test, target_arch = "wasm32"))]
    pub(crate) fn resident_bytes(&self) -> usize {
        self.cache.banks.capacity()
    }

    #[cfg(test)]
    pub(crate) fn corrupt_previous(&mut self) {
        assert!(self.resident_bytes() > 0);
        self.cache.banks.fill(u8::MAX);
    }

    #[cfg(test)]
    pub(crate) fn fault(&self) -> Option<Fault> {
        self.fault
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn publish(&self) {
        LIVE_STATUS.set(Status {
            enabled: self.enabled,
            fault: self.fault,
            references: self.references,
            candidates: self.candidates,
            builds: self.builds,
            hits: self.hits,
            releases: self.releases,
            resident_bytes: self.resident_bytes(),
            max_output_bytes: self.max_output_bytes,
        });
    }
}

#[cfg(all(feature = "sampler-live", target_arch = "wasm32"))]
#[derive(Clone, Copy, Default, serde::Serialize)]
struct Status {
    enabled: bool,
    fault: Option<Fault>,
    references: u64,
    candidates: u64,
    builds: u64,
    hits: u64,
    releases: u64,
    resident_bytes: usize,
    max_output_bytes: usize,
}

#[cfg(all(feature = "sampler-live", target_arch = "wasm32"))]
thread_local! {
    static LIVE_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LIVE_STATUS: std::cell::Cell<Status> = std::cell::Cell::default();
}

#[cfg(all(feature = "sampler-live", target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_set_live_sampler(enabled: bool) {
    LIVE_ENABLED.set(enabled);
}

#[cfg(all(feature = "sampler-live", target_arch = "wasm32"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn perf_live_sampler() -> String {
    serde_json::to_string(&LIVE_STATUS.get()).expect("finite live sampler status")
}

#[cfg(any(test, all(feature = "sampler-experiment", target_arch = "wasm32")))]
fn assert_same(a: &Trace, b: &Trace) -> Result<(), Fault> {
    let bits = |&(start, end): &(Vec2, Vec2)| [start.x, start.y, end.x, end.y].map(f32::to_bits);
    if a.len() != b.len() || a.iter().map(bits).ne(b.iter().map(bits)) {
        return Err("ordered centerline bit mismatch");
    }
    Ok(())
}

#[cfg(all(feature = "sampler-experiment", target_arch = "wasm32"))]
#[path = "sampler_replay.rs"]
mod replay;
#[cfg(all(feature = "sampler-experiment", target_arch = "wasm32"))]
pub(crate) use replay::{observe_frame, observe_sample};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::Position;

    #[cfg(feature = "sampler-live")]
    #[test]
    fn live_attempt_change_retires_even_when_ink_revisions_coincide() {
        let mut first = Paths::default();
        let mut next = Paths::default();
        for y in -13..=13 {
            first.record([-20, y], [40, 0]);
            next.record([y, -20], [0, 40]);
        }
        assert_eq!(first.revision(), next.revision());
        let mut live = Live::default();
        let bounds = [-24, 24, -24, 24];
        live.set_enabled(true);
        live.frame(true, 1, first.revision());
        for origin in [[0, 0], [1, 0]] {
            assert_same(
                &live.sample(&first, origin, bounds, 1),
                &first.segments(origin, bounds),
            )
            .unwrap();
        }
        assert_eq!(live.resident_bytes(), 87_576);
        live.frame(true, 2, next.revision());
        assert_eq!(live.resident_bytes(), 0);
        assert!(live.cache.previous.is_none());
        let origin = [2, 0];
        assert_same(
            &live.sample(&next, origin, bounds, 2),
            &next.segments(origin, bounds),
        )
        .unwrap();
        assert_eq!(live.hits, 0);
    }

    #[cfg(feature = "sampler-live")]
    #[test]
    fn wide_zoom_uses_reference_sampling_without_quarantining_the_trial() {
        let mut ink = Paths::default();
        for y in -13..=13 {
            ink.record([-20, y], [40, 0]);
        }
        let mut live = Live::default();
        live.set_enabled(true);
        live.frame(true, 1, ink.revision());
        let narrow = [-24, 24, -24, 24];
        let wide = [-114, 115, -76, 77];
        for (bounds, warm) in [
            (narrow, false),
            (narrow, true),
            (wide, false),
            (narrow, false),
            (narrow, true),
        ] {
            assert_same(
                &live.sample(&ink, [0, 0], bounds, 1),
                &ink.segments([0, 0], bounds),
            )
            .unwrap();
            assert_eq!(live.fault(), None);
            assert_eq!(live.resident_bytes() > 0, warm);
        }
    }

    #[test]
    fn stamped_history_is_rejected_before_lattice_only_sampling() {
        let mut ink = Paths::default();
        ink.dot([3, -1], Vec2::new(0.125, 0.5));
        let window = Window::new([0, 0], [-9, 9, -9, 9]).unwrap();
        assert_eq!(order(&ink), Err(STAMPED_HISTORY));
        assert_eq!(sample::<false>(&ink, window, None), Err(STAMPED_HISTORY));
        let mut cache = Cache::default();
        assert_eq!(
            cache.candidate(&ink, window, 1, true, &mut 0, &mut 0),
            Err(STAMPED_HISTORY)
        );
        assert!(cache.banks.is_empty());
        let point = Vec2::new(3.125, -0.5);
        assert!(
            ink.segments(window.origin, window.bounds)
                .contains(&(point, point))
        );
    }

    #[test]
    fn candidate_matches_reference_across_wrap_rebase_phases_and_revisions() {
        let mut ink = Paths::default();
        let origins = [[0, 0], [i64::MAX - 5, i64::MIN + 5]];
        let mut cache = Cache::default();
        let mut hits = 0;
        let mut builds = 0;
        for (attempt, origin) in origins.into_iter().enumerate() {
            for half in [[0, 0], [1, 1], [1, 0], [0, 1]] {
                for y in -10..=10 {
                    let base = offset(origin, [-16, y]);
                    ink.record_exact(Position { cell: base, half }, [64, 0], 1.0);
                }
                let a = offset(origin, [2, 11]);
                let b = offset(origin, [3, 11]);
                ink.record_exact(Position { cell: a, half }, [2, 0], 0.2);
                ink.record_exact(Position { cell: b, half }, [-2, 0], 0.1);
                ink.record_exact(
                    Position {
                        cell: offset(origin, [13, 12]),
                        half,
                    },
                    [2, 0],
                    f32::EPSILON,
                );
            }
            for (delta, bounds) in [
                ([0, 0], [-21, 21, -17, 17]),
                ([1, -2], [-20, 21, -17, 18]),
                ([9, 1], [-24, 20, -15, 16]),
                ([i64::MIN, 0], [-18, 19, -15, 15]),
            ] {
                let w = Window::new(offset(origin, delta), bounds).unwrap();
                let r = ink.segments(w.origin, w.bounds);
                assert_same(&r, &sample::<false>(&ink, w, None).unwrap()).unwrap();
                assert_same(
                    &r,
                    &cache
                        .candidate(&ink, w, attempt as u64, true, &mut builds, &mut hits)
                        .unwrap(),
                )
                .unwrap();
            }
            ink.clear();
        }
        assert_eq!(builds, 2);
        assert_eq!(hits, 2);
        assert_eq!(cache.banks.capacity(), 0);
    }
}
