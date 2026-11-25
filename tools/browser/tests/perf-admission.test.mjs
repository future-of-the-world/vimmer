import assert from 'node:assert/strict';
import test from 'node:test';
import { checkPageErrors, validateAnchorOverlap, validatePhase, validateView, verifyCopy } from '../lib/perf-admission.mjs';

function fixture(mode = 'palette', fullmap = true) {
  const state = { mode, fullmap, motion: 'full', cell: ['0', '0'], half: [0, 0], replaying: true };
  const view = { origin: ['0', '0'], center: [0, 0], settled_segments: 20000 };
  const before = { public: structuredClone(state), map_view: structuredClone(view) };
  const raw = { rust: { public: state, map_view: view, map_framing: 'follow' },
    runtimeErrors: [], visibility: 'visible', focused: true, admission: { blur: 0, hidden: 0 }, droppedFrames: 0 };
  return { before, raw };
}

test('diagnostic absence cannot pass performance admission', () => {
  const { raw } = fixture(); raw.rust = null;
  assert.throws(() => validatePhase('hub-idle', null, raw, true), /diagnostic admission/);
  assert.equal(validatePhase('hub-idle', null, raw, false), false);
});

test('Palette startup observations reject the old hub scene', () => {
  const palette = fixture('palette', false);
  assert.equal(validatePhase('palette-idle', palette.before, palette.raw, true), true);
  const hub = fixture('hub', false);
  assert.throws(() => validatePhase('palette-idle', hub.before, hub.raw, true), /unexpected scene/);
});

test('requested DPR and actual logical/backing dimensions are checked', () => {
  const view = { css: [960, 640], backing: [1920, 1280],
    rust: { logical: [960, 640], physical: [1920, 1280] } };
  validateView(view, 2, '2');
  assert.throws(() => validateView(view, 1, '2'), /DPR/);
  view.rust.logical[0] = 480;
  assert.throws(() => validateView(view, 2, '2'), /logical view/);
});

test('a dropped Journey hold is rejected rather than measured as live movement', () => {
  const { before, raw } = fixture('journey', false);
  assert.throws(() => validatePhase('journey-live', before, raw, true), /did not move/);
  raw.rust.public.cell[0] = '1';
  assert.equal(validatePhase('journey-live', before, raw, true), true);
});

test('a dropped Inspect pan is rejected; exact rebased centers establish movement', () => {
  const { before, raw } = fixture();
  raw.rust.map_framing = 'inspect';
  assert.throws(() => validatePhase('dense-fullmap-inspect-pan', before, raw, true), /did not change/);
  raw.rust.map_view.origin[0] = '9223372036854775807';
  assert.equal(validatePhase('dense-fullmap-inspect-pan', before, raw, true), true);
});

test('optional Journey wide phases require actual fullmap zoom and Inspect displacement', () => {
  const { before, raw } = fixture('journey', true);
  raw.rust.map_view.pitch = 16;
  assert.throws(() => validatePhase('journey-fullmap-settled', before, raw, true), /furthest zoom/);
  raw.rust.map_view.pitch = 9.05;
  assert.equal(validatePhase('journey-fullmap-settled', before, raw, true), true);
  raw.rust.map_framing = 'inspect';
  raw.rust.map_view.center[0] = 0.25;
  assert.equal(validatePhase('journey-fullmap-inspect-pan', before, raw, true), true);
});

test('an empty dense scene and ended playback fail admission', () => {
  const { before, raw } = fixture();
  raw.rust.map_view.settled_segments = 1;
  assert.throws(() => validatePhase('dense-fullmap-settled', before, raw, true), /crosshatch/);
  raw.rust.public.replaying = false;
  assert.throws(() => validatePhase('dense-fullmap-active-follow', before, raw, true), /playback/);
});

test('paired overlap admission checks toggles, sampler calls, and anchor partitions', () => {
  const counts = (requests = 0, overlap_anchors = 0, new_anchors = 0) => ({ requests, overlap_anchors, new_anchors });
  const anchor_overlap = { eligible_equal_key: counts(), eligible_changed_key: counts(),
    cold_or_post_inactivity: counts(), generation_changed: counts(), ink_revision_changed: counts() };
  const census = { anchor_overlap, totals: { requests: 1, invariant_failures: 0,
    matching_key_opportunities: 0, requested_window_anchors_q: { sum: 10 } },
    actual_retained_sample_bytes: 0, persistent_metadata_bytes_including_stage_totals: 800 };
  const after = { map_builder: 'split_lean', stages: [{ name: 'fullmap_sample', calls: 1 }],
    settled_sample_shadow_census: census };
  const before = structuredClone(after);
  const follow = 'dense-fullmap-active-follow';
  anchor_overlap.eligible_changed_key = counts(1, 9, 1);
  validateAnchorOverlap(follow, before, after, true);
  assert.throws(() => validateAnchorOverlap(follow, before, after, false), /expected overlap probe off/);
  assert.throws(() => validateAnchorOverlap('dense-fullmap-active-inspect', before, after, true), /fixed view/);
  anchor_overlap.eligible_changed_key = counts(1, 9, 2);
  assert.throws(() => validateAnchorOverlap(follow, before, after, true), /partition Q/);
  anchor_overlap.eligible_changed_key = counts();
  anchor_overlap.ink_revision_changed = counts(1, 9, 1);
  assert.throws(() => validateAnchorOverlap(follow, before, after, true), /invalid window/);
  before.settled_sample_shadow_census.anchor_overlap = census.anchor_overlap = null;
  validateAnchorOverlap(follow, before, after, false);
  assert.throws(() => validateAnchorOverlap(follow, before, after, true), /expected overlap probe on/);
  after.stages[0].calls++;
  assert.throws(() => validateAnchorOverlap(follow, before, after, false), /sampler call count/);
});

test('runtime errors and transient foreground loss reject a recovered phase', () => {
  const { before, raw } = fixture('hub', false);
  raw.runtimeErrors.push('page failure');
  assert.throws(() => validatePhase('hub-idle', before, raw, true), /runtime errors/);
  raw.runtimeErrors = [];
  raw.admission.blur = 1;
  assert.throws(() => validatePhase('hub-idle', before, raw, true), /foreground interrupted/);
});

test('page errors are retained before a navigation can discard their probe', async () => {
  const report = { errors: [] };
  await assert.rejects(checkPageErrors({ evaluate: async () => ['failure before navigation'] }, report),
    /must not be discarded/);
  assert.deepEqual(report.errors, ['failure before navigation']);
  await checkPageErrors({ evaluate: async () => [] }, report);
});

test('copy checks cannot pass on the value that paste left in the stub', async () => {
  const previous = globalThis.window;
  globalThis.window = { __vimmerClipboard: 'gdlkg' };
  const page = { evaluate: async fn => fn() };
  try {
    await assert.rejects(verifyCopy(page, async () => {}, 'gdlkg'), /sentinel/);
    await verifyCopy(page, async () => { window.__vimmerClipboard = 'gdlkg'; }, 'gdlkg');
    await assert.rejects(verifyCopy(page, async () => { window.__vimmerClipboard = 'old-command'; }, 'gdlkg'), /sentinel/);
  } finally {
    if (previous === undefined) delete globalThis.window;
    else globalThis.window = previous;
  }
});
