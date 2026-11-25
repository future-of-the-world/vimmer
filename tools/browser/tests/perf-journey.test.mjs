import assert from 'node:assert/strict';
import test from 'node:test';
import { journeyTimingMs, parseCommits, summarizeJourneyTiming, validateCommit, validateCumulativeSample,
  validateFollow, validateInspect, validateInspectDisplacement, validateWide } from '../experiments/perf-journey.mjs';

test('Journey timing is optional and uses a bounded window', () => {
  assert.equal(journeyTimingMs(), null);
  assert.equal(journeyTimingMs('4000'), 4000);
  for (const value of ['', '999', '10001', '1e3', '-2000']) assert.throws(() => journeyTimingMs(value));
});

test('Journey timing separates callback wall time, intervals, and Rust stage means', () => {
  const snapshot = n => ({ measurement_epoch: 1, stages:
    ['frame_update', 'fullmap_sample', 'fullmap_terrain', 'fullmap_ink'].map(name =>
      ({ name, calls: n, total_ms: n * 2 })) });
  const raw = { before: snapshot(100), after: snapshot(130), elapsedMs: 1000, frameCount: 30,
    frames: Array.from({ length: 30 }, (_, i) => ({ timestamp: i * 16, cpuMs: i + 1 })) };
  const result = summarizeJourneyTiming(raw);
  assert.deepEqual(result.rafIntervalMs, { count: 29, p50: 16, p95: 16, p99: 16, max: 16 });
  assert.deepEqual(result.rafCallbackWallMs, { count: 30, p50: 15, p95: 29, p99: 30, max: 30 });
  assert.deepEqual(result.rust.fullmap_sample, { calls: 30, wallMs: 60, meanWallMs: 2 });
  assert.match(result.warning, /Few samples/);
  assert.throws(() => summarizeJourneyTiming({ ...raw, frameCount: 31 }), /lost timing sample/);
  assert.throws(() => summarizeJourneyTiming({ ...raw, after: { ...raw.after, measurement_epoch: 2 } }), /reset/);
  assert.throws(() => summarizeJourneyTiming({ ...raw, after: raw.before }), /Missing or invalid Rust timing work/);
});

test('cumulative census admits startup and rejects a later reset regardless of counts', () => {
  const before = { measurementEpoch: 1, frames: 29,
    sample: { invariant_failures: 0, measurement_resets: 1, requests: 0 }, stages: { fullmap_sample: { calls: 0 } } };
  validateCumulativeSample(before);
  const after = structuredClone(before);
  after.frames += 20;
  validateCumulativeSample(after, before);
  assert.throws(() => validateCumulativeSample({ ...after, measurementEpoch: 2 }, before), /startup measurement reset/);
  assert.throws(() => validateCumulativeSample({ ...after, frames: 5 }, before), /went backwards/);
  after.sample.invariant_failures = 1;
  assert.throws(() => validateCumulativeSample(after, before), /Invalid cumulative sample census/);
});

function commitFiles() {
  const header = 'batch\tmoves\tbytes\tcell_x\tcell_y\thalf_x\thalf_y\tframes\tsession_moves\tink_rev\tedges\ttips\tphases';
  const scripts = [], rows = [];
  for (let batch = 1; batch <= 28; batch++) {
    const moves = batch < 28 ? 1024 : 400;
    const script = `g${'fl'.repeat(moves)}g`;
    scripts.push(script);
    rows.push([batch, moves, script.length, 40, 32, 1, 0, 7, batch + 1, batch * 50, 20, 2, 3]);
  }
  return { rows, scripts, parse: () => parseCommits([header, ...rows.map(row => row.join('\t')), ''].join('\n'),
    [...scripts, ''].join('\n')) };
}

function cuts() {
  const dense = { public: { mode: 'journey', motion: 'full', moves: 29, cell: ['40', '32'], half: [0, 0],
    generation: 2, attempt: 1, level: null, fullmap: true, minimap_size: 3, ink_revision: 28_048,
    moving: false, recording: false, replaying: false, transitioning: false, pen_down: true },
  ink: { edges: 12854, tips: 2340, shifted_phases: 3, spawn: true, edge_slots: 17_920, tip_slots: 3334 } };
  const before = { ...structuredClone(dense), framing: 'follow', frames: 100,
    map: { origin: ['40', '32'], center: [0.25, 0], pitch: 9.049647,
      visible: [[-51, -29], [52, 29]], settled_segments: 15_194 },
    sample: { requested_window_anchors_q: { max: 6136 } },
    stages: { fullmap_sample: { calls: 5 }, fullmap_terrain: { calls: 5, meshes: 5 },
      fullmap_ink: { calls: 5, meshes: 10 }, fullmap_dynamic: { calls: 5, meshes: 5 } } };
  Object.assign(before.public, { motion: 'full', moves: 30, moving: true, replaying: true });
  const after = structuredClone(before);
  after.map.center[0] = 0.5;
  after.frames++;
  for (const entry of Object.values(after.stages)) for (const field of Object.keys(entry)) entry[field]++;
  return { before, after, dense };
}

test('parseCommits keeps separate clipboard batches and exact half-cell publication rows', () => {
  const { parse, scripts } = commitFiles();
  const commits = parse();
  assert.equal(commits.length, 28);
  assert.deepEqual(commits.map(row => row.script), scripts);
  assert.deepEqual(commits[27], { batch: 28, script: scripts[27], cell: ['40', '32'], half: [1, 0], moves: 29,
    ink_revision: 1400, ink: { edges: 20, tips: 2, shifted_phases: 3, spawn: true } });
});

test('parseCommits rejects malformed, mismatched, reordered or merged fixture data', () => {
  for (const [mutate, message] of [
    [f => f.rows.pop(), /28 TSV commits/],
    [f => f.scripts.splice(0, 2, f.scripts[0] + f.scripts[1]), /one script per TSV/],
    [f => { [f.rows[0], f.rows[1]] = [f.rows[1], f.rows[0]]; }, /commit order/],
    [f => { f.rows[0][2]--; }, /script length/],
    [f => { f.scripts[0] = f.scripts[0].replace('fl', 'xl'); }, /script length\/shape/],
    [f => { f.rows[0][5] = 2; }, /half-cell/],
    [f => { f.rows[0][4] = '1e1'; }, /numeric field/],
    [f => { f.rows[0][8]++; }, /move count/],
    [f => { f.rows[1][9] = f.rows[0][9]; }, /inventory counters/],
  ]) {
    const fixture = commitFiles();
    mutate(fixture);
    assert.throws(fixture.parse, message);
  }
});

test('validateCommit checks same-visit idle result after instant playback and exact manifest publication', () => {
  const expected = commitFiles().parse()[0];
  const { dense: visit } = cuts();
  const cut = structuredClone(visit);
  Object.assign(cut.public, { minimap_size: 0, fullmap: false, cell: expected.cell, half: expected.half,
    moves: expected.moves, ink_revision: expected.ink_revision });
  Object.assign(cut.ink, expected.ink);
  validateCommit(cut, expected, visit);
  for (const [section, key, value, message] of [
    ['public', 'generation', 3, /visit/], ['public', 'pen_down', false, /visit/],
    ['public', 'replaying', true, /motion counter reset/], ['public', 'motion', 'none', /motion counter reset/],
    ['public', 'cell', ['39', '32'], /cell/], ['public', 'half', [0, 0], /half/],
    ['public', 'moves', 3, /moves/], ['public', 'ink_revision', 51, /ink_revision/],
    ['ink', 'spawn', false, /inventory/], ['ink', 'tips', 5, /inventory/], ['ink', 'shifted_phases', 2, /inventory/],
  ]) {
    const wrong = structuredClone(cut);
    wrong[section][key] = value;
    assert.throws(() => validateCommit(wrong, expected, visit), message);
  }
});

test('validateWide rejects wrong zoom, region, clip/lattice bounds and sparse samples', () => {
  const { before } = cuts();
  validateWide(before);
  for (const [mutate, message] of [
    [s => { s.map.pitch = 10.76; }, /furthest/],
    [s => { s.map.origin[0] = '50'; }, /retrace region/],
    [s => { s.map.visible[1][0] = 123; }, /lattice bounds/],
    [s => { s.map.visible[0][1] = 1; }, /lattice bounds/],
    [s => { s.map.settled_segments = 9999; }, /density/],
    [s => { s.sample.requested_window_anchors_q.max = 123 * 89 + 1; }, /lattice guard/],
  ]) {
    const wrong = structuredClone(before);
    mutate(wrong);
    assert.throws(() => validateWide(wrong), message);
  }
});

test('validateFollow needs actual rendered displacement and advancing settled work despite unchanged public ink', () => {
  const { before, after, dense } = cuts();
  assert.deepEqual(after.public.cell, before.public.cell);
  validateFollow(before, after, dense);
  for (const [mutate, message] of [
    [s => { s.map = before.map; }, /crosshair/],
    [s => { s.frames = before.frames; }, /new frames/],
    [s => { s.stages.fullmap_sample.calls--; }, /fullmap_sample/],
    [s => { s.stages.fullmap_terrain.meshes--; }, /fullmap_terrain/],
    [s => { s.stages.fullmap_ink.calls--; }, /fullmap_ink/],
    [s => { s.public.ink_revision++; }, /revision/],
    [s => { s.ink.edge_slots++; }, /inventory/],
    [s => { s.public.moves++; }, /active Full/],
    [s => { s.public.cell[0] = '41'; }, /legal retrace/],
    [s => { s.public.replaying = false; }, /active Full/],
  ]) {
    const wrong = structuredClone(after);
    mutate(wrong);
    assert.throws(() => validateFollow(before, wrong, dense), message);
  }
});

test('validateInspectDisplacement distinguishes public endpoint movement from a changing map', () => {
  const { before, dense } = cuts();
  before.framing = 'inspect';
  const after = structuredClone(before);
  after.frames++;
  after.stages.fullmap_dynamic.calls++; // Dynamic draw is not settled work.
  validateInspect(before, after, dense);
  assert.throws(() => validateInspectDisplacement(before, after, dense), /settled endpoint/);
  after.public.cell[0] = '42';
  validateInspectDisplacement(before, after, dense);
  for (const [mutate, message] of [
    [s => { s.map.center[0] = 0.5; }, /projection/],
    [s => { s.stages.fullmap_sample.calls++; }, /fullmap_sample/],
    [s => { s.stages.fullmap_terrain.calls++; }, /fullmap_terrain/],
    [s => { s.stages.fullmap_ink.meshes++; }, /fullmap_ink/],
    [s => { s.public.generation++; }, /visit/],
    [s => { s.framing = 'follow'; }, /active Full/],
  ]) {
    const wrong = structuredClone(after);
    mutate(wrong);
    assert.throws(() => validateInspectDisplacement(before, wrong, dense), message);
  }
});
