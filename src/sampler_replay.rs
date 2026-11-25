//! Capture only the admitted public sampler requests; run one frozen arm at a time.
use super::*;
use crate::map_view::{Framing, Projection};
use bevy::platform::time::Instant;
use serde_json::{Value, json};
use std::{cell::RefCell, hint::black_box};
use wasm_bindgen::prelude::*;

const MAX_EVENTS: usize = 4096;
#[derive(Clone, Copy)]
struct Request {
    window: Window,
    len: usize,
    digest: u64,
    pitch: f32,
    center: Vec2,
}
#[derive(Clone, Copy)]
struct Frame {
    request: Option<Request>,
    attempt: u64,
    revision: u64,
    follows: bool,
    active: bool,
    ink_index: u8,
}
const _: () = assert!(size_of::<Frame>() <= 128);

struct Workload {
    name: &'static str,
    frames: Vec<Frame>,
    inks: Vec<Paths>,
    steady_from: usize,
}
impl Workload {
    fn new(name: &'static str, limit: usize) -> Result<Self, Fault> {
        Ok(Self {
            name,
            frames: reserve(limit)?,
            inks: Vec::new(),
            steady_from: 0,
        })
    }
    fn ink(&self, frame: Frame) -> &Paths {
        &self.inks[usize::from(frame.ink_index)]
    }
}
struct Capture {
    dense: Workload,
    controls: Vec<Workload>,
    recording: bool,
    pending: Option<Request>,
    stamp: Option<(u64, u64, [u8; 4])>,
    failure: Option<Fault>,
    verified: bool,
}
thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}
fn digest(trace: &Trace) -> u64 {
    trace
        .iter()
        .flat_map(|&(a, b)| [a.x, a.y, b.x, b.y])
        .fold(0xcbf29ce484222325, |h, v| {
            (h ^ u64::from(v.to_bits())).wrapping_mul(0x100000001b3)
        })
}
fn js(error: Fault) -> JsValue {
    JsValue::from_str(error)
}
#[wasm_bindgen]
pub fn sampler_capture_start() -> Result<(), JsValue> {
    CAPTURE.with_borrow_mut(|slot| {
        *slot = None;
        *slot = Some(Capture {
            dense: Workload::new("dense", MAX_EVENTS).map_err(js)?,
            controls: Vec::new(),
            recording: true,
            pending: None,
            stamp: None,
            failure: None,
            verified: false,
        });
        Ok(())
    })
}
pub fn observe_sample(ink: &Paths, attempt: u64, p: Projection, trace: &Trace) {
    CAPTURE.with_borrow_mut(|slot| {
        let Some(c) = slot.as_mut().filter(|c| c.recording && c.failure.is_none()) else {
            return;
        };
        let result = (|| {
            if c.pending.is_some() {
                return Err("multiple settled requests per paint");
            }
            let phase_order = order(ink)?;
            let identity = (attempt, ink.revision(), phase_order);
            if c.stamp.is_some_and(|old| old != identity) {
                return Err("dense ink or attempt changed within capture");
            }
            if c.stamp.is_none() {
                let frozen = ink.clone();
                if order(&frozen)? != phase_order {
                    return Err("cloned phase ordering changed");
                }
                c.dense.inks.push(frozen);
                c.stamp = Some(identity);
            }
            let [[x0, y0], [x1, y1]] = p.visible();
            let window = Window::new(p.origin, [x0 as i32, x1 as i32, y0 as i32, y1 as i32])?;
            if window.q() != p.sample_count() {
                return Err("sample_count changed");
            }
            c.pending = Some(Request {
                window,
                len: trace.len(),
                digest: digest(trace),
                pitch: p.pitch,
                center: p.center,
            });
            Ok(())
        })();
        if let Err(e) = result {
            c.failure = Some(e);
        }
    });
}
pub fn observe_frame(attempt: u64, revision: u64, active: bool, framing: Framing) {
    CAPTURE.with_borrow_mut(|slot| {
        let Some(c) = slot.as_mut().filter(|c| c.recording && c.failure.is_none()) else {
            return;
        };
        if c.dense.frames.len() == MAX_EVENTS {
            c.failure = Some("capture event cap reached");
            return;
        }
        c.dense.frames.push(Frame {
            request: c.pending.take(),
            attempt,
            revision,
            follows: active && framing == Framing::Follow,
            active,
            ink_index: 0,
        });
    });
}

#[derive(Default)]
struct Audit {
    requests: u64,
    builds: u64,
    hits: u64,
    max_output: usize,
    max_accelerator: usize,
    max_pairs: usize,
    changed_key_requests: u64,
    changed_key_total: usize,
    changed_key_shared: usize,
}
fn verify(work: &Workload) -> Result<Value, Fault> {
    let mut cache = Cache::default();
    let mut audit = Audit::default();
    let mut previous = None::<Window>;
    for (index, &frame) in work.frames.iter().enumerate() {
        if !frame.follows {
            cache = Cache::default();
            previous = None;
        }
        let Some(request) = frame.request else {
            continue;
        };
        let ink = work.ink(frame);
        let window = request.window;
        if ink.revision() != frame.revision {
            return Err("fixture revision differs from recorded revision");
        }
        let reference = ink.segments(window.origin, window.bounds);
        if work.name == "dense"
            && (reference.len() != request.len || digest(&reference) != request.digest)
        {
            return Err("frozen path differs from the captured ordered output");
        }
        let uncached = sample::<false>(ink, window, None)?;
        assert_same(&reference, &uncached)?;
        let cached = cache.candidate(
            ink,
            window,
            frame.attempt,
            frame.follows,
            &mut audit.builds,
            &mut audit.hits,
        )?;
        assert_same(&reference, &cached)?;
        audit.requests += 1;
        audit.max_pairs = audit.max_pairs.max(reference.len());
        audit.max_output = audit
            .max_output
            .max(16 * uncached.capacity().max(cached.capacity()));
        audit.max_accelerator = audit
            .max_accelerator
            .max(cache.banks.capacity() + size_of::<Cache>());
        if let Some(old) = previous.filter(|&old| index >= work.steady_from && old != window) {
            audit.changed_key_requests += 1;
            audit.changed_key_total += window.q();
            audit.changed_key_shared += window.intersection(old).map_or(0, Overlap::count);
        }
        previous = frame.follows.then_some(window);
    }
    if audit.max_output > 5_604_880 || audit.max_accelerator > 88_600 {
        return Err("sampler memory budget violated");
    }
    if work.name == "dense"
        && (audit.requests < 90
            || audit.max_pairs < 10_000
            || audit.hits == 0
            || audit.changed_key_total == 0
            || audit.changed_key_shared * 100 < audit.changed_key_total * 98
            || work.frames.first().is_none_or(|f| f.active)
            || work.frames.last().is_none_or(|f| f.active))
    {
        return Err("dense workload did not admit the expected cold-to-retired Follow trace");
    }
    Ok(json!({"name": work.name, "frames": work.frames.len(),
        "activeFrames": work.frames.iter().filter(|f| f.active).count(), "requests": audit.requests,
        "builds": audit.builds, "hits": audit.hits, "maxPairs": audit.max_pairs,
        "maxOutputBytes": audit.max_output, "maxRetainedBytes": audit.max_accelerator,
        "changedKeyRequests": audit.changed_key_requests, "changedKeyTotal": audit.changed_key_total,
        "changedKeyShared": audit.changed_key_shared}))
}

fn control(name: &'static str, kind: u8) -> Workload {
    let mut work = Workload::new(name, 100).expect("bounded fixed control");
    let mut ink = Paths::default();
    if kind == 1 {
        for i in 0..20 {
            ink.record([i, i], [1, 1]);
        }
    }
    if kind >= 2 {
        for y in -18..=18 {
            ink.record([-24, y], [48, 0]);
            if kind == 3 {
                for x in -24..=24 {
                    ink.record_progress([x, y], [0, 1], 0.3);
                    ink.record_progress([x, y + 1], [0, -1], 0.25);
                }
            }
        }
    }
    let mut changed = ink.clone();
    changed.record([0, 0], [10, 10]);
    work.inks.extend([ink, changed]);
    let inactive = Frame {
        request: None,
        follows: false,
        active: false,
        attempt: 1,
        revision: 0,
        ink_index: 0,
    };
    work.frames.push(inactive);
    for i in 0..48 {
        let follows = kind != 5;
        let ink_index = if kind == 2 { (i % 2) as u8 } else { 0 };
        let [origin_x, origin_y] = if kind == 4 {
            [i * 500, 0]
        } else {
            [i / 3, i % 2]
        };
        let (half_x, half_y) = if kind < 2 { (54, 39) } else { (42, 34) };
        let window = Window::new([origin_x, origin_y], [-half_x, half_x, -half_y, half_y]).unwrap();
        let request = (kind != 5).then_some(Request {
            window,
            len: 0,
            digest: 0,
            pitch: 10.0,
            center: Vec2::ZERO,
        });
        work.frames.push(Frame {
            request,
            active: true,
            follows,
            attempt: if kind == 4 { 1 + i as u64 } else { 1 },
            revision: work.inks[usize::from(ink_index)].revision(),
            ink_index,
        });
        if kind == 4 {
            work.frames.push(inactive);
        }
    }
    work.frames.push(inactive);
    work
}

#[wasm_bindgen]
pub fn sampler_steady_begin() -> Result<(), JsValue> {
    CAPTURE.with_borrow_mut(|slot| {
        let c = slot
            .as_mut()
            .filter(|state| state.recording)
            .ok_or_else(|| js("capture not running"))?;
        if let Some(error) = c.failure {
            return Err(js(error));
        }
        c.dense.steady_from = c.dense.frames.len();
        Ok(())
    })
}

#[wasm_bindgen]
pub fn sampler_capture_stop() -> Result<String, JsValue> {
    CAPTURE.with_borrow_mut(|slot| {
        let c = slot.as_mut().filter(|c| c.recording).ok_or_else(|| js("capture not running"))?;
        c.recording = false;
        if let Some(error) = c.failure { return Err(js(error)); }
        c.controls = ["empty", "sparse", "churn", "tip-heavy", "cold-jump", "fixed"]
            .into_iter().enumerate().map(|(i, name)| control(name, i as u8)).collect();
        let mut audits = vec![verify(&c.dense).map_err(js)?];
        for work in &c.controls { audits.push(verify(work).map_err(js)?); }
        c.verified = true;
        let frames = c.dense.frames.iter().map(|f| json!({"attempt": f.attempt.to_string(),
            "revision": f.revision.to_string(), "active": f.active, "follow": f.follows,
            "request": f.request.map(|r| json!({"origin": r.window.origin.map(|x| x.to_string()), "bounds": r.window.bounds,
                "len": r.len, "digest": format!("{:016x}",r.digest), "pitch": r.pitch, "center": r.center.to_array()}))
        })).collect::<Vec<_>>();
        Ok(json!({"oracle": audits, "frames": frames, "recordBytes": size_of::<Frame>(), "steadyFrom": c.dense.steady_from}).to_string())
    })
}

#[inline(never)]
fn replay<const ARM: u8>(work: &Workload) -> Result<(), Fault> {
    let mut cache = Cache::default();
    let (mut builds, mut hits) = (0, 0);
    for &frame in black_box(work.frames.as_slice()) {
        if ARM == 2 && !frame.follows {
            cache = Cache::default();
        }
        let Some(request) = frame.request else {
            continue;
        };
        let window = request.window;
        let ink = work.ink(frame);
        let out = match ARM {
            0 => ink.segments(window.origin, window.bounds),
            1 => sample::<false>(ink, window, None)?,
            2 => cache.candidate(
                ink,
                window,
                frame.attempt,
                frame.follows,
                &mut builds,
                &mut hits,
            )?,
            _ => unreachable!(),
        };
        black_box(out.as_slice());
    }
    Ok(())
}
#[wasm_bindgen]
pub fn sampler_measure(name: &str, arm: u8, repeats: u32) -> Result<f64, JsValue> {
    if !(1..=2_000_000).contains(&repeats) || arm > 2 {
        return Err(js("invalid replay parameters"));
    }
    CAPTURE.with_borrow(|slot| {
        let c = slot
            .as_ref()
            .filter(|c| c.verified)
            .ok_or_else(|| js("verify replay before timing"))?;
        let workload = std::iter::once(&c.dense)
            .chain(&c.controls)
            .find(|work| work.name == name)
            .ok_or_else(|| js("unknown replay workload"))?;
        let start = Instant::now();
        match arm {
            0 => (0..repeats).try_for_each(|_| replay::<0>(workload)),
            1 => (0..repeats).try_for_each(|_| replay::<1>(workload)),
            2 => (0..repeats).try_for_each(|_| replay::<2>(workload)),
            _ => unreachable!(),
        }
        .map_err(js)?;
        Ok(start.elapsed().as_secs_f64() * 1000.0)
    })
}
#[wasm_bindgen]
pub fn sampler_discard() {
    CAPTURE.with_borrow_mut(|slot| *slot = None);
}
