import assert from 'node:assert/strict';
import test from 'node:test';
import { lifecycleOptions, validateCheckpoint, validateClear, validateDense, validateFresh, validatePrivateNone, validateRetry } from '../experiments/perf-lifecycle.mjs';

const url = 'http://127.0.0.1:8765/';
const stage = (calls = 0, meshes = 0, payload_bytes = 0) => ({ calls, meshes, payload_bytes });
const level = { index: 0, id: 'first-step', max_moves: 1, target: ['4', '0'] };
const map = (pitch = 80, settled_segments = 1) => ({ origin: ['-1', '-1'], center: [3, 1], pitch,
  visible: [[-6, -3], [10, 6]], settled_segments });
const ink = (spawn = true) => ({ edges: 0, tips: 0, edge_slots: 0, tip_slots: 0, dots: 0, dot_slots: 0,
  dot_cells: 0, dot_cell_slots: 0, shifted_phases: 0, spawn });
const fresh = (mode = 'level', generation = 1, attempt = 1) => ({
  public: { mode, generation, attempt, level: mode === 'level' ? level : null, moves: 0, transitioning: false,
    moving: false, recording: false, replaying: false, cell: ['0', '0'], half: [0, 0],
    fullmap: mode === 'level', motion: 'full', ink_revision: 0, pen_down: true, minimap_size: 3 },
  ink: ink(), framing: 'follow', map: mode === 'level' ? map() : null,
  stages: { fullmap_sample: stage(1), fullmap_terrain: stage(1, 1), fullmap_ink: stage(1, 2, 600) },
});

const retry = () => {
  const fit = fresh(), before = { ...fresh(), framing: 'inspect', map: map(67) };
  const landing = structuredClone(before), reset = fresh('level', 2, 2);
  Object.assign(landing.public, { transitioning: true, moves: 1, cell: ['1', '0'] });
  Object.assign(landing.ink, { edges: 1, edge_slots: 3 });
  landing.map.settled_segments = 2;
  landing.stages.fullmap_sample.calls++;
  reset.stages.fullmap_sample.calls = 3;
  reset.stages.fullmap_terrain.meshes++;
  return [fit, before, landing, reset];
};

const palette = () => {
  const before = fresh('palette', 4), drawn = structuredClone(before);
  for (const s of [before, drawn]) Object.assign(s.public, { motion: 'full', fullmap: true });
  Object.assign(drawn.public, { moves: 1, cell: ['42', '30'], ink_revision: 100 });
  Object.assign(drawn.ink, { edges: 20_321, tips: 127, edge_slots: 28_672, tip_slots: 400, shifted_phases: 2 });
  drawn.map = map(9.05, 19_941);
  drawn.stages.fullmap_sample.calls++;
  drawn.stages.fullmap_ink = stage(2, 4, 1_000_000);
  const cleared = structuredClone(drawn);
  cleared.ink = ink(false);
  cleared.public.ink_revision++;
  cleared.map.settled_segments = 0;
  cleared.stages.fullmap_sample.calls++;
  cleared.stages.fullmap_ink.meshes += 2;
  return [before, drawn, cleared];
};

test('lifecycleOptions accepts only bounded repeat counts and a lane-local directory', () => {
  const env = { VIMMER_URL: url };
  const { retries, cycles, run, dpr } = lifecycleOptions(env);
  assert.deepEqual({ retries, cycles, run, dpr }, { retries: 1, cycles: 1, run: 'pilot', dpr: 2 });
  assert.equal(lifecycleOptions({ ...env, VIMMER_LEVEL_RETRIES: '20' }).retries, 20);
  assert.equal(lifecycleOptions({ ...env, VIMMER_PALETTE_LIFECYCLES: '5' }).cycles, 5);
  for (const invalid of [{ VIMMER_LEVEL_RETRIES: '21' }, { VIMMER_LEVEL_RETRIES: '2e0' },
    { VIMMER_PALETTE_LIFECYCLES: '0' }, { VIMMER_PALETTE_LIFECYCLES: '6' }, { VIMMER_LIFECYCLE_RUN: '../bad' },
    { VIMMER_URL: 'http://example.com/' }, { VIMMER_URL: 'http://localhost/app?stale=1' }]) {
    assert.throws(() => lifecycleOptions({ ...env, ...invalid }));
  }
});

test('Phase B selects its own lane and does not accept Phase A repetition counts', () => {
  const env = { VIMMER_URL: url };
  assert.equal(lifecycleOptions(env).phase, 'a');
  assert.equal(lifecycleOptions({ ...env, VIMMER_LIFECYCLE_PHASE: 'b' }).phase, 'b');
  assert.throws(() => lifecycleOptions({ ...env, VIMMER_LIFECYCLE_PHASE: 'c' }));
  assert.throws(() => lifecycleOptions({ ...env, VIMMER_LIFECYCLE_PHASE: 'b', VIMMER_LEVEL_RETRIES: '20' }));
});

test('validatePrivateNone needs pending work and rejects intermediate public changes', () => {
  const [before] = palette();
  before.map = map(9.05);
  before.frames = 9;
  before.stages.none_work = stage(3);
  const pending = structuredClone(before);
  pending.frames++;
  pending.public.replaying = true;
  pending.public.motion = 'none';
  pending.stages.none_work.calls++;
  const canceled = structuredClone(pending);
  canceled.frames++;
  canceled.public.replaying = false;
  canceled.public.motion = 'full';
  const recording = structuredClone(before);
  recording.frames++;
  recording.public.recording = true;
  validatePrivateNone(before, recording, 'recording');
  assert.throws(() => validatePrivateNone(before, recording, 'pending'));
  const earlyInk = structuredClone(recording);
  earlyInk.public.ink_revision++;
  assert.throws(() => validatePrivateNone(before, earlyInk, 'recording'));
  validatePrivateNone(before, pending, 'pending');
  validatePrivateNone(before, canceled, 'idle');
  for (const mutate of [
    cut => { cut.public.replaying = false; },
    cut => { cut.public.motion = 'full'; },
    cut => { cut.public.moves++; },
    cut => { cut.public.cell[0] = '42'; },
    cut => { cut.public.pen_down = false; },
    cut => { cut.public.ink_revision++; },
    cut => { cut.ink.edges++; },
    cut => { cut.ink.dots++; },
    cut => { cut.map.settled_segments++; },
    cut => { cut.stages.fullmap_sample.calls++; },
    cut => { cut.stages.none_work.calls = before.stages.none_work.calls; },
    cut => { cut.frames = before.frames; },
  ]) {
    const cut = structuredClone(pending);
    mutate(cut);
    assert.throws(() => validatePrivateNone(before, cut, 'pending'));
  }
});

test('validateCheckpoint rejects a background, replaced, reduced or unattributable observation', () => {
  const cut = { ...fresh(), frames: 10, view: { camera_area: [960, 640], logical: [960, 640],
    physical: [1920, 1280], scale_factor: 2, msaa_samples: 4 },
  canvas: { css: [960, 640], backing: [1920, 1280], dpr: 2 },
  renderer: 'ANGLE (Apple M2 Max)', builders: { map: 'split_lean', ink: 'primitives' },
  wasm: { pages: 100, bytes: 6_553_600, memories: 1 },
  admission: { focused: true, canvasFocused: true, visibility: 'visible', blur: 0, canvasBlur: 0, hidden: 0,
    errors: [], navigations: 1, pages: 1, sameDocument: true, startupError: false } };
  validateCheckpoint(cut);
  for (const [field, values] of [['admission', { canvasFocused: false, blur: 1, errors: ['panic'],
    navigations: 2, pages: 2, sameDocument: false }], ['view', { msaa_samples: 1 }],
  ['canvas', { backing: [960, 640] }], ['wasm', { memories: 2, bytes: 1 }]]) {
    for (const [key, value] of Object.entries(values)) {
      assert.throws(() => validateCheckpoint({ ...cut, [field]: { ...cut[field], [key]: value } }));
    }
  }
});

test('validateRetry requires an exact inked non-goal landing and same-level automatic fit reset', () => {
  validateRetry(...retry());
  for (const reject of [
    ([, , landing]) => { landing.public.cell = ['4', '0']; },
    ([, , landing]) => { landing.public.moves = 0; },
    ([, , landing]) => { landing.ink.edges = 0; },
    ([, , , reset]) => { reset.public.attempt = 1; },
    ([, , , reset]) => { reset.public.level = { ...level, index: 1 }; },
    ([, , , reset]) => { reset.framing = 'inspect'; },
    ([, , , reset]) => { reset.map.pitch = 67; },
    ([, , , reset]) => { reset.ink = { ...ink(), edges: 1 }; },
  ]) {
    const states = retry(); reject(states); assert.throws(() => validateRetry(...states));
  }
});

test('validateClear and validateFresh distinguish in-place clear from a new visit', () => {
  const [, dense, cleared] = palette();
  validateClear(dense, cleared);
  validateFresh(fresh('palette', 6), 'palette', 6);
  assert.throws(() => validateClear(dense, { ...cleared, ink: ink() }), /remove all public trace/);
  assert.throws(() => validateClear(dense, { ...cleared, public: { ...cleared.public, generation: 5 } }));
  assert.throws(() => validateClear(dense, { ...cleared, public: { ...cleared.public, cell: ['0', '0'] } }));
  assert.throws(() => validateFresh({ ...fresh('palette', 6), ink: ink(false) }, 'palette', 6), /new spawn seed/);
  const stamped = { ...ink(), dots: 1, dot_slots: 1, dot_cells: 1, dot_cell_slots: 1 };
  assert.throws(() => validateFresh({ ...fresh('palette', 6), ink: stamped }, 'palette', 6), /new spawn seed/);
});

test('validateDense requires one published batch with matched projection and actual mesh work', () => {
  const [before, drawn] = palette();
  validateDense(before, drawn);
  assert.throws(() => validateDense(before, { ...drawn, stages: before.stages }), /mesh work/);
  assert.throws(() => validateDense(before, { ...drawn, map: map(9.05, 100) }), /projection not admitted/);
  assert.throws(() => validateDense(before, { ...drawn, public: { ...drawn.public, moves: 2 } }));
  assert.throws(() => validateDense(before, drawn, { ...drawn, map: map(9.25, 19_941) }));
});
