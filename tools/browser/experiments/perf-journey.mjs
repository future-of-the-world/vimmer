// Headed Chrome admission with an optional timing window. No game-state injection.
import assert from 'node:assert/strict';
import { assetDigest as hash, verifyPilotAssets } from '../lib/verified-pilot-assets.mjs';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { installProbe } from '../lib/browser-probe.mjs';
import { verifyCopy } from '../lib/perf-admission.mjs';
import { validateCheckpoint, validateFresh } from './perf-lifecycle.mjs';

const evidence = new URL('../../../target/perf-journey/fixture/evidence/', import.meta.url);
const reference = new URL('../../../target/perf-journey/perf-web/', import.meta.url);
const outputRoot = new URL('../../../target/perf-journey/browser/', import.meta.url);
const fixtureHashes = {
  'journey-enter.vimmerscript': '72b289ec78e0a928c565480a435453e30acb92eddb3b78ff168b28737cf6a849',
  'journey-stage.vimmerscript': 'a9754933bd96d7edc2402e5089132664823f6dbfe79fd329810b220e126fd378',
  'journey-fill.vimmerscript': '9dee4d50457ea44685b519c224769f830352b103b6c904b5e638f71214fbab35',
  'journey-retrace.vimmerscript': '4d55c87d9edbd052ad6910df2e5b210e8275c46713dd0fa2aefdf947ed414512',
  'journey-commits.tsv': 'e8dbc99f29343fc66d5cda61079e6548df88cea05d08adcbfac57ea3c8e7dcd0',
};
const referenceHashes = {
  'index.html': '050c6cf11b05a12f377c940342678d9360e3b8f96fac6f2d05b85d98a6bf4b7d',
  'vimmer.js': '2c00269290d721dba8d34adc19c533d69362c86946ff0535b61978a9a050be31',
  'vimmer_bg.wasm': 'a51dffb7f5fb2b607514ad993ad01f528db45b56fdde27d20cd3bdeb24a9c0eb',
};
const viewport = { width: 960, height: 640 };
const dpr = 2;
const floorPitch = 9.049647;
const latticeLimit = [123, 89];
const minSegments = 10_000;
const columns = 'batch\tmoves\tbytes\tcell_x\tcell_y\thalf_x\thalf_y\tframes\tsession_moves\tink_rev\tedges\ttips\tphases';
const stageFields = {
  fullmap_sample: ['calls'], fullmap_terrain: ['calls', 'meshes'], fullmap_ink: ['calls', 'meshes'],
};
const nonnegative = n => Number.isSafeInteger(n) && n >= 0;
const idle = p => !p.moving && !p.replaying && !p.recording;
const endpoint = p => [p.cell, p.half];
const point = ({ origin, center }) => origin.map((cell, axis) => Number(cell) + center[axis]);
const closePitch = (a, b) => Math.abs(a - b) <= 0.000_01;
const inventory = ({ edges, tips, shifted_phases, spawn }) => ({ edges, tips, shifted_phases, spawn });
const stageCheckpoint = { cell: ['40', '32'], half: [0, 0], moves: 1, ink_revision: 0,
  ink: { edges: 0, tips: 0, shifted_phases: 0, spawn: true } };

export function parseCommits(tsv, fill) {
  assert(tsv.endsWith('\n') && fill.endsWith('\n'), 'Expected LF-terminated fixture files');
  const [header, ...rows] = tsv.slice(0, -1).split('\n');
  const scripts = fill.slice(0, -1).split('\n');
  assert.equal(header, columns, 'Invalid checkpoint TSV header');
  assert.equal(rows.length, 28, 'Expected 28 TSV commits');
  assert.equal(scripts.length, rows.length, 'Expected one script per TSV commit');
  let revision = 0;
  return rows.map((row, i) => {
    const label = `TSV batch ${i + 1}`;
    const fields = row.split('\t');
    assert(fields.length === 13 && fields.every(s => /^(0|-?[1-9]\d*)$/.test(s) && Number.isSafeInteger(Number(s))),
      `${label}: invalid numeric field`);
    const [batch, moves, bytes, x, y, hx, hy, frames, sessionMoves, rev, edges, tips, phases] = fields.map(Number);
    const script = scripts[i];
    assert(batch === i + 1 && sessionMoves === batch + 1, `${label}: invalid commit order or move count`);
    assert(moves === (batch === 28 ? 400 : 1024) && /^g(?:f[hjkl])+g$/.test(script) &&
      bytes === moves * 2 + 2 && bytes === Buffer.byteLength(script), `${label}: script length/shape mismatch`);
    assert([hx, hy].every(n => n === 0 || n === 1), `${label}: invalid half-cell bits`);
    assert(frames > 0 && rev > revision && [edges, tips].every(nonnegative) && phases === 3,
      `${label}: invalid replay/inventory counters`);
    revision = rev;
    return { batch, script, cell: [String(x), String(y)], half: [hx, hy], moves: sessionMoves,
      ink_revision: rev, ink: { edges, tips, shifted_phases: phases, spawn: true } };
  });
}

async function verifiedFile(directory, name, expected) {
  const contents = await readFile(new URL(name, directory));
  assert.equal(hash(contents), expected, `${name}: pinned SHA-256 mismatch`);
  return contents;
}

export async function loadFixture() {
  const [enter, stage, fill, retrace, tsv] = await Promise.all(Object.entries(fixtureHashes).map(async ([name, digest]) =>
    (await verifiedFile(evidence, name, digest)).toString('utf8')));
  return { enter, stage, retrace, commits: parseCommits(tsv, fill) };
}

export function validateCommit(cut, expected, visit) {
  const p = cut.public;
  validateVisit(cut, visit);
  assert(p.motion === 'full' && p.minimap_size === 0 && !p.fullmap && idle(p), 'Expected a settled commit with the motion counter reset');
  for (const key of ['cell', 'half', 'moves', 'ink_revision']) assert.deepEqual(p[key], expected[key], `Commit ${key}`);
  assert.deepEqual(inventory(cut.ink), expected.ink, 'Commit ink inventory');
}

export function validateCumulativeSample(cut, previous) {
  const { sample, frames, measurementEpoch } = cut;
  assert.equal(measurementEpoch, 1, 'Expected only the startup measurement reset');
  assert(sample.invariant_failures === 0 && sample.measurement_resets === 1, 'Invalid cumulative sample census');
  assert(nonnegative(sample.requests) && nonnegative(frames), 'Invalid cumulative counter');
  assert.equal(sample.requests, cut.stages.fullmap_sample.calls, 'Sampler census/call mismatch');
  if (previous) {
    assert(frames >= previous.frames && sample.requests >= previous.sample.requests, 'Cumulative measurement went backwards');
  }
}

function validateVisit(cut, visit) {
  const p = cut.public;
  assert(p.mode === 'journey' && p.generation === visit.public.generation && p.attempt === visit.public.attempt &&
    p.level === null && !p.transitioning && p.pen_down, 'Unexpected Journey visit/state change');
}

function inRetrace([x, y]) {
  return x >= 40 && x <= 42 && y === 32;
}

export function validateWide(cut) {
  const m = cut.map;
  assert(m && closePitch(m.pitch, floorPitch), 'Expected furthest Journey pitch');
  assert(m.origin.length === 2 && m.origin.every(n => /^-?\d+$/.test(n) && Number.isSafeInteger(Number(n))) &&
    m.center.length === 2 && m.center.every(n => n >= 0 && n < 1) && inRetrace(point(m)),
  'Invalid projection or projected center outside the retrace region');
  const [low, high] = m.visible;
  const dimensions = latticeLimit.map((limit, axis) => {
    const width = high[axis] - low[axis] + 1;
    assert(Number.isSafeInteger(low[axis]) && Number.isSafeInteger(high[axis]) && width > 0 && width <= limit &&
      low[axis] <= m.center[axis] && high[axis] >= m.center[axis], 'Projection exceeded Journey lattice bounds');
    return width;
  });
  assert(Number.isSafeInteger(m.settled_segments) && m.settled_segments >= minSegments &&
    m.settled_segments <= 32 * dimensions[0] * dimensions[1] + 1, 'Invalid settled sample density');
  assert(cut.sample.requested_window_anchors_q.max > 0 &&
    cut.sample.requested_window_anchors_q.max <= latticeLimit[0] * latticeLimit[1], 'Sampler exceeded lattice guard');
}

function validateActive(cut, dense, framing) {
  validateVisit(cut, dense);
  const p = cut.public;
  assert(p.fullmap && p.minimap_size === 3 && p.motion === 'full' && p.replaying && !p.recording &&
    cut.framing === framing && p.moves === dense.public.moves + 1, 'Expected the active Full retrace');
  assert(p.half.length === 2 && p.half.every(n => n === 0) &&
    ['40', '42'].includes(p.cell[0]) && p.cell[1] === '32', 'Public endpoint left the legal retrace');
  assert.equal(p.ink_revision, dense.public.ink_revision, 'Retrace changed public ink revision');
  assert.deepEqual(cut.ink, dense.ink, 'Retrace changed public ink inventory');
  validateWide(cut);
}

function validateWork(before, after, increased) {
  for (const [stage, fields] of Object.entries(stageFields)) {
    for (const field of fields) {
      const a = before.stages[stage][field], b = after.stages[stage][field];
      assert(increased ? b > a : b === a, `${stage}.${field}: expected ${increased ? 'more work' : 'no new work'}`);
    }
  }
}

export function validateFollow(before, after, dense) {
  validateActive(before, dense, 'follow');
  validateActive(after, dense, 'follow');
  assert(after.frames > before.frames, 'No new frames in Follow');
  assert.notDeepEqual(point(after.map), point(before.map), 'Follow rendered crosshair did not move');
  validateWork(before, after, true);
}

export function validateInspect(before, after, dense) {
  validateActive(before, dense, 'inspect');
  validateActive(after, dense, 'inspect');
  assert(after.frames > before.frames, 'No new frames in Inspect');
  assert.deepEqual(after.map, before.map, 'Inspect projection or density changed');
  validateWork(before, after, false);
}

export function validateInspectDisplacement(before, after, dense) {
  validateInspect(before, after, dense);
  assert.notDeepEqual(endpoint(after.public), endpoint(before.public), 'No new public settled endpoint in Inspect');
}

function installAdmission() {
  const a = window.__vimmerJourney = { blur: 0, canvasBlur: 0, hidden: 0, contextLost: 0 };
  window.addEventListener('blur', event => {
    if (a.armed && event.target === window) a.blur++;
    if (a.armed && event.target === document.querySelector('#vimmer')) a.canvasBlur++;
  }, true);
  document.addEventListener('visibilitychange', () => {
    if (a.armed && document.visibilityState !== 'visible') a.hidden++;
  });
  window.addEventListener('webglcontextlost', () => a.contextLost++, true);
}

function loopbackUrl(input) {
  const url = new URL(input);
  assert(url.protocol === 'http:' && ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname) &&
    !url.username && !url.password && !url.search && !url.hash && url.pathname === '/',
  'VIMMER_URL must be a loopback HTTP root URL');
  return url.href;
}

export function journeyTimingMs(value) {
  if (value === undefined) return null;
  assert(/^\d+$/.test(value) && Number(value) >= 1_000 && Number(value) <= 10_000,
    'VIMMER_JOURNEY_TIMING_MS must be 1000–10000');
  return Number(value);
}

export function summarizeJourneyTiming({ before, after, frames, frameCount, elapsedMs }) {
  assert(Number.isFinite(elapsedMs) && elapsedMs > 0, 'Invalid timing window');
  assert(frameCount === frames.length && frameCount >= 30 && frameCount <= 8192,
    'Too few callbacks or a lost timing sample');
  assert(before.measurement_epoch === after.measurement_epoch, 'Rust counters reset during timing');
  const dist = values => {
    assert(values.every(x => Number.isFinite(x) && x >= 0), 'Invalid timing sample');
    const sorted = [...values].sort((a, b) => a - b);
    const at = p => sorted[Math.ceil(sorted.length * p) - 1];
    return { count: sorted.length, p50: at(0.5), p95: at(0.95), p99: at(0.99), max: sorted.at(-1) };
  };
  const byName = snapshot => new Map(snapshot.stages.map(stage => [stage.name, stage]));
  const start = byName(before), end = byName(after);
  const rust = Object.fromEntries(['frame_update', 'fullmap_sample', 'fullmap_terrain', 'fullmap_ink'].map(name => {
    const a = start.get(name), b = end.get(name);
    const calls = b.calls - a.calls, wallMs = b.total_ms - a.total_ms;
    assert(Number.isSafeInteger(calls) && calls > 0 && Number.isFinite(wallMs) && wallMs >= 0,
      `Missing or invalid Rust timing work: ${name}`);
    return [name, { calls, wallMs, meanWallMs: wallMs / calls }];
  }));
  return { elapsedMs, rafIntervalMs: dist(frames.slice(1).map((f, i) => f.timestamp - frames[i].timestamp)),
    rafCallbackWallMs: dist(frames.map(f => f.cpuMs)), rust,
    ...(frameCount < 100 ? { warning: 'Few samples; tail percentiles are descriptive.' } : {}) };
}

async function servedReference(url, destination) {
  for (const [name, digest] of Object.entries(referenceHashes)) {
    const href = new URL(name === 'index.html' ? '' : name, url).href;
    const response = await fetch(href, { redirect: 'error', signal: AbortSignal.timeout(15_000) });
    assert(response.ok && response.url === href, `Unexpected HTTP response for ${name}`);
    destination[name] = hash(await response.arrayBuffer());
    assert.equal(destination[name], digest, `Served ${name} is not the pinned perf reference`);
  }
}

async function runPilot(browser, report, fixture) {
  const { url } = report.options;
  const context = await browser.newContext({ viewport, deviceScaleFactor: dpr, serviceWorkers: 'block' });
  await context.addInitScript(installProbe);
  await context.addInitScript(installAdmission);
  let pages = 0, navigations = 0;
  const pageErrors = report.pageErrors;
  context.on('page', () => { pages++; });
  const page = await context.newPage();
  page.on('framenavigated', frame => { if (frame === page.mainFrame()) navigations++; });
  page.on('pageerror', error => pageErrors.push(String(error)));
  page.on('crash', () => pageErrors.push('Chrome page crashed'));
  page.on('console', msg => { if (msg.type() === 'error') pageErrors.push(msg.text()); });
  page.setDefaultTimeout(15_000);
  report.step = 'load pinned reference';
  const verified = await verifyPilotAssets(page, url, referenceHashes);
  const index = await verified.whileLoading(page.goto(url));
  assert(index?.ok() && index.url() === url);
  await page.bringToFront();
  await verified.whileLoading(page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null,
    null, { timeout: 90_000 }));
  report.loadedAssets = verified.check();
  report.step = 'initial canvas activation';
  await page.locator('#vimmer').click({ position: { x: 480, y: 320 } });
  await page.evaluate(async () => {
    const module = await import('./vimmer.js');
    if (typeof module.perf_snapshot !== 'function' || Object.keys(module).some(name => /sampler|compact_palette_grid/.test(name))) {
      throw new Error('Expected the perf-only reference exports');
    }
    window.__vimmerJourney.read = module.perf_snapshot;
    window.__vimmerJourney.armed = true;
  });
  await page.waitForTimeout(180);
  let baseline, previous;
  const read = async () => {
    const cut = await page.evaluate(() => {
      const a = window.__vimmerJourney, probe = window.__vimmerProbe;
      const rust = JSON.parse(a.read());
      const canvas = document.querySelector('#vimmer'), rect = canvas.getBoundingClientRect();
      const bytes = probe.memories.reduce((sum, memory) => sum + memory.buffer.byteLength, 0);
      const { requests, invariant_failures, measurement_resets, observed_segments_n,
        observed_capacity_c, requested_window_anchors_q } = rust.settled_sample_shadow_census.totals;
      return { pageMs: performance.now(), frames: rust.frames, measurementEpoch: rust.measurement_epoch,
        public: rust.public, ink: rust.public_ink_inventory,
        map: rust.map_view, framing: rust.map_framing, view: rust.view, renderer: probe.renderer,
        canvas: { css: [rect.width, rect.height], backing: [canvas.width, canvas.height], dpr: devicePixelRatio },
        builders: { map: rust.map_builder, ink: rust.ink_builder },
        admission: { focused: document.hasFocus(), canvasFocused: document.activeElement === canvas,
          visibility: document.visibilityState, blur: a.blur, canvasBlur: a.canvasBlur, hidden: a.hidden,
          contextLost: a.contextLost, startupError: !document.querySelector('#error').hidden, errors: probe.runtimeErrors },
        wasm: { bytes, pages: bytes / 65_536, memories: probe.memories.length },
        sample: { requests, invariant_failures, measurement_resets, observed_segments_n, observed_capacity_c,
          requested_window_anchors_q },
        stages: Object.fromEntries(rust.stages.map(({ name, calls, meshes, payload_bytes, vertices, indices }) =>
          [name, { calls, meshes, payload_bytes, vertices, indices }])) };
    });
    Object.assign(cut.admission, { pages, navigations, sameDocument: page.url() === url,
      errors: [...cut.admission.errors, ...pageErrors] });
    report.lastObservation = cut;
    validateCheckpoint(cut, baseline);
    assert.equal(cut.admission.contextLost, 0, 'WebGL context was lost');
    validateCumulativeSample(cut, previous);
    previous = cut;
    return cut;
  };
  const save = (label, cut) => { report.checkpoints.push({ label, ...cut }); return cut; };
  const at = async (label, predicate, timeout = 5_000, poll = 60) => {
    report.step = label;
    const end = performance.now() + timeout;
    do {
      const cut = await read();
      if (predicate(cut)) return save(label, cut);
      await page.waitForTimeout(poll);
    } while (performance.now() < end);
    assert.fail(`Did not observe ${label}; see lastObservation`);
  };
  const tap = key => page.keyboard.press(key, { delay: 90 });
  const paced = async key => { await tap(key); await page.waitForTimeout(180); };
  const paste = async text => {
    await page.evaluate(value => { window.__vimmerClipboard = value; }, text);
    await tap('Control+v');
  };
  const copy = async (label, text) => {
    report.step = `${label}/copy`;
    await verifyCopy(page, paced, text);
    report.copies.push(label);
  };
  baseline = save('hub', await read());
  validateFresh(baseline, 'hub', baseline.public.generation);
  assert(baseline.public.motion === 'full' && baseline.public.minimap_size === 0 && !baseline.public.fullmap);
  report.step = 'journey/enter-paste';
  await paste(fixture.enter);
  const visit = await at('journey/spawn', s => s.public.mode === 'journey' && idle(s.public));
  validateFresh(visit, 'journey', baseline.public.generation + 1);
  assert(visit.public.motion === 'full' && visit.public.minimap_size === 0 && !visit.public.fullmap);
  const commit = async (label, text, expected, before) => {
    const script = 'rr' + text;
    report.step = `${label}/paste`;
    await paste(script);
    const cut = await at(label, s => {
      validateVisit(s, visit);
      if (s.public.moves !== before.public.moves) return true;
      assert.deepEqual(endpoint(s.public), endpoint(before.public), 'None published an intermediate endpoint');
      assert.equal(s.public.ink_revision, before.public.ink_revision, 'None published intermediate ink revision');
      assert.deepEqual(s.ink, before.ink, 'None published intermediate inventory');
      return false;
    }, 20_000);
    validateCommit(cut, expected, visit);
    await copy(label, script);
    const checked = save(`${label}/after-copy`, await read());
    validateCommit(checked, expected, visit);
    assert.deepEqual(checked.ink, cut.ink, 'Copy changed full public ink inventory');
    return checked;
  };
  let filled = await commit('stage', fixture.stage, stageCheckpoint, visit);
  for (const row of fixture.commits) filled = await commit(`fill/${row.batch}`, row.script, row, filled);
  const validateUnchanged = (cut, motion, size) => {
    validateVisit(cut, visit);
    assert.deepEqual(cut.public, { ...filled.public, motion, minimap_size: size, fullmap: cut.map !== null },
      'Map setup changed gameplay state');
    assert.deepEqual(cut.ink, filled.ink, 'Map setup changed public ink');
  };
  for (let size = 1; size <= 3; size++) {
    await paced('i');
    const cut = await at(`minimap/${size}`, s => s.public.minimap_size === size);
    validateUnchanged(cut, 'full', size);
    assert(!cut.public.fullmap, 'A short I press opened fullmap');
  }
  report.step = 'fullmap/hold-i';
  await page.keyboard.down('i');
  let wide;
  try { wide = await at('fullmap/entry', s => s.public.fullmap); }
  finally { await page.keyboard.up('i'); }
  const oldFloor = 904 / 84;
  for (const [i, pitch] of [16 / Math.SQRT2, oldFloor, floorPitch].entries()) {
    validateUnchanged(wide, 'full', 3);
    assert(wide.framing === 'follow');
    assert.deepEqual(point(wide.map), [40, 32]);
    if (i === 0) assert.equal(wide.map.pitch, 16);
    await paced('-');
    wide = await at(`fullmap/minus-${i + 1}`, s => closePitch(s.map?.pitch, pitch));
  }
  validateUnchanged(wide, 'full', 3);
  validateWide(wide);
  report.step = 'fullmap/minus-4-hold';
  await page.keyboard.down('-');
  let held;
  try {
    const pressed = await read();
    held = await at('fullmap/minus-4-held', s => s.frames > pressed.frames);
    assert.deepEqual(held.map, wide.map, 'Fourth minus changed the furthest projection while held');
  } finally { await page.keyboard.up('-'); }
  const saturated = await at('fullmap/minus-4-no-op', s => s.frames > held.frames);
  assert.deepEqual(saturated.map, wide.map, 'Fourth minus changed the furthest projection on release');
  assert.equal(saturated.framing, 'follow');
  validateWork(wide, saturated, false);
  validateUnchanged(saturated, 'full', 3);
  const dense = saturated;
  validateUnchanged(dense, 'full', 3);
  validateWide(dense);
  assert.equal(dense.framing, 'follow');
  assert.deepEqual(dense.map, saturated.map);

  report.step = 'retrace/paste';
  await paste(fixture.retrace);
  let follow = await at('follow/retrace-start', s => {
    validateVisit(s, dense);
    return s.public.replaying && s.public.moving && s.public.moves === dense.public.moves + 1;
  });
  validateActive(follow, dense, 'follow');
  await copy('retrace', fixture.retrace);
  for (const [index, fractional] of [true, false].entries()) {
    const next = await at(`follow/displacement-${index + 1}`, s => {
      validateActive(s, dense, 'follow');
      const [x] = point(s.map);
      return x !== point(follow.map)[0] && (!fractional || !Number.isInteger(x));
    }, 8_000, 120);
    validateFollow(follow, next, dense);
    follow = next;
  }
  if (report.options.timingMs !== null) {
    report.step = 'follow/timing';
    const start = save('follow/timing-start', await read());
    validateActive(start, dense, 'follow');
    const raw = await page.evaluate(async ms => {
      const probe = window.__vimmerProbe, read = window.__vimmerJourney.read;
      const before = JSON.parse(read());
      probe.beginPhase();
      const time = performance.now();
      await new Promise(resolve => setTimeout(resolve, ms));
      const elapsedMs = performance.now() - time;
      probe.phase = false;
      const after = JSON.parse(read());
      return { before, after, elapsedMs, frames: probe.frameSamples(), frameCount: probe.frameCount };
    }, report.options.timingMs);
    // Keep raw evidence even if the window later fails an admission check.
    report.timing = { kind: 'dense-active-journey-follow', raw };
    const end = save('follow/timing-end', await read());
    validateActive(end, dense, 'follow');
    validateWork(start, end, true);
    assert(raw.elapsedMs >= report.options.timingMs - 1 && raw.elapsedMs <= report.options.timingMs + 1_000,
      'Timing window exceeded its allowed duration');
    report.timing.summary = summarizeJourneyTiming(raw);
  }
  report.step = 'inspect/toggle';
  await tap('\\');
  const transition = await at('inspect/first-observed', s => {
    validateActive(s, dense, s.framing === 'inspect' ? 'inspect' : 'follow');
    return s.framing === 'inspect';
  });
  await page.waitForTimeout(300);
  let fixed = await at('inspect/fixed', s => s.frames > transition.frames);
  validateInspect(transition, fixed, dense);
  for (let n = 1; n <= 2; n++) {
    const next = await at(`inspect/displacement-${n}`, s => {
      if (s.frames === fixed.frames) return false;
      validateInspect(fixed, s, dense);
      return s.public.cell[0] !== fixed.public.cell[0];
    }, 8_000, 120);
    validateInspectDisplacement(fixed, next, dense);
    fixed = next;
  }
  report.step = 'final asset identity';
  verified.check();
  await servedReference(url, report.finalAssets);
  const final = save('final', await read());
  validateInspect(fixed, final, dense);
}

async function main() {
  const run = process.env.VIMMER_JOURNEY_RUN;
  assert(/^[a-zA-Z0-9_-]{1,64}$/.test(run ?? ''), 'Set a fresh simple VIMMER_JOURNEY_RUN name');
  const output = new URL(`${run}/`, outputRoot);
  await mkdir(outputRoot, { recursive: true });
  await mkdir(output); // Never overwrite a previous admission or rejection.
  const report = { schema: 1, scenario: 'chrome-wide-dense-journey-admission', passed: false,
    options: { run, viewport, dpr, timingMs: null }, launch: { channel: 'chrome', headless: false, serviceWorkers: 'block', backend: 'webgl2' },
    fixtureHashes, referenceHashes, servedAssets: {}, finalAssets: {}, checkpoints: [], copies: [], pageErrors: [],
    scope: { work: 'cumulative Rust calls and emitted mesh payload/counts, not timings or live ownership',
      wasm: 'page-observed exported Wasm linear capacity, not live allocator bytes',
      follow: 'rendered map center equals the player crosshair', inspect: 'exact public settled endpoint, not rendered fractions',
      unmeasured: ['real clipboard', 'frame/stage timing acceptance', 'clip pixels', 'GPU work/ownership', 'physical presentation'] } };
  let browser, interrupted, closing, watchdog;
  const close = () => browser && (closing ??= browser.close());
  const interrupt = signal => { interrupted = signal; close()?.catch(() => {}); };
  process.once('SIGINT', interrupt);
  process.once('SIGTERM', interrupt);
  try {
    report.step = 'verify pinned fixture and reference';
    report.options.url = loopbackUrl(process.env.VIMMER_URL);
    report.options.timingMs = journeyTimingMs(process.env.VIMMER_JOURNEY_TIMING_MS);
    const fixture = await loadFixture();
    for (const [name, digest] of Object.entries(referenceHashes)) await verifiedFile(reference, name, digest);
    await servedReference(report.options.url, report.servedAssets);
    report.step = 'launch installed headed Chrome';
    const { chromium } = await import('playwright');
    assert(!interrupted);
    browser = await chromium.launch({ channel: 'chrome', headless: false, timeout: 30_000 });
    assert(!interrupted);
    report.chromeVersion = browser.version();
    await Promise.race([runPilot(browser, report, fixture), new Promise((_, reject) => {
      watchdog = setTimeout(() => reject(new Error('Admission watchdog expired')), 12 * 60_000);
    })]);
    report.passed = true;
  } catch (error) {
    report.failure = String(error.stack || error);
    console.error(report.failure);
  } finally {
    clearTimeout(watchdog);
    try { await close(); }
    catch (error) { report.cleanup = String(error); report.passed = false; }
    process.off('SIGINT', interrupt);
    process.off('SIGTERM', interrupt);
    if (interrupted) { report.interrupted = interrupted; report.passed = false; }
    if (report.passed) { delete report.lastObservation; delete report.step; }
    const results = new URL('results.json', output);
    await writeFile(results, JSON.stringify(report, null, 2) + '\n', { flag: 'wx' });
    console.log(`${report.passed ? 'Admitted' : 'Rejected'}: ${results.pathname}`);
    if (!report.passed) process.exitCode = 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
