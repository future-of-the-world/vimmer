// Same-page lifecycle and None cancellation admission, not a timing benchmark.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, writeFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { charge, denseCrosshatch } from '../lib/browser-fixtures.mjs';
import { installProbe } from '../lib/browser-probe.mjs';
import { servedAssets } from '../lib/build-identity.mjs';
import { validateView, verifyCopy } from '../lib/perf-admission.mjs';
import { verifyPilotAssets } from '../lib/verified-pilot-assets.mjs';

const viewport = { width: 960, height: 640 };
const dpr = 2;
const wasmPageBytes = 65_536;
const quietMs = 300;
const pollMs = 40;
const firstStep = { index: 0, id: 'first-step', max_moves: 1, target: ['4', '0'] };
const emptyInk = { edges: 0, tips: 0, edge_slots: 0, tip_slots: 0, dots: 0, dot_slots: 0,
  dot_cells: 0, dot_cell_slots: 0, shifted_phases: 0, spawn: false };
const dense = 'rr' + denseCrosshatch();
// Keep the final endpoint and ink of the dense fixture. The pen-up round trips
// extend private execution across multiple frames without adding public ink.
const denseNone = `${dense.slice(0, -1)};${charge(999)}u${charge(32)}ulhpp;g`;
const rebase = `;${charge(42)}h${charge(30)}j;`;
const hash = data => createHash('sha256').update(data).digest('hex');
const position = (p, cell) => p.cell[0] === String(cell[0]) && p.cell[1] === String(cell[1]) &&
  p.half[0] === 0 && p.half[1] === 0;
const idle = p => !p.moving && !p.recording && !p.replaying;
const projection = ({ origin, center, pitch, visible }) => ({ origin, center, pitch, visible });
const denseInventory = ({ edges, tips, shifted_phases }) => ({ edges, tips, shifted_phases });
const stage = (cut, name) => cut.stages[name];
const work = (before, after, name, field) => stage(after, name)[field] - stage(before, name)[field];

export function lifecycleOptions(env) {
  const bounded = (name, max) => {
    const text = env[name] ?? '1';
    assert(/^[1-9]\d*$/.test(text) && Number(text) <= max, `${name} must be 1–${max}`);
    return Number(text);
  };
  assert(env.VIMMER_URL, 'Set VIMMER_URL to a lane-local perf build');
  const url = new URL(env.VIMMER_URL);
  assert(url.protocol === 'http:' && ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname) &&
    !url.username && !url.password && !url.search && !url.hash && url.pathname.endsWith('/'),
    'VIMMER_URL must be a loopback HTTP directory URL ending in /');
  const run = env.VIMMER_LIFECYCLE_RUN ?? 'pilot';
  assert(/^[a-zA-Z0-9_-]{1,64}$/.test(run), 'Use a fresh simple VIMMER_LIFECYCLE_RUN name');
  const phase = env.VIMMER_LIFECYCLE_PHASE ?? 'a';
  assert(phase === 'a' || phase === 'b', 'VIMMER_LIFECYCLE_PHASE must be a or b');
  const retries = bounded('VIMMER_LEVEL_RETRIES', 20), cycles = bounded('VIMMER_PALETTE_LIFECYCLES', 5);
  assert(phase === 'a' || (retries === 1 && cycles === 1), 'Phase B does not repeat Phase A trials');
  return { url: url.href, run, phase, retries, cycles, quietMs, pollMs, viewport, dpr };
}

export function validateCheckpoint(cut, baseline) {
  const a = cut.admission;
  assert(a.focused && a.canvasFocused && a.visibility === 'visible', 'Game canvas lost foreground');
  assert.deepEqual([a.blur, a.canvasBlur, a.hidden], [0, 0, 0], 'Foreground interrupted between cuts');
  assert.deepEqual(a.errors, [], 'Runtime errors');
  assert.equal(a.navigations, 1, 'Expected exactly one top-level navigation');
  assert.equal(a.pages, 1, 'Expected exactly one page');
  assert(a.sameDocument && !a.startupError, 'Page document changed or reported a startup error');
  validateView({ ...cut.canvas, rust: cut.view }, cut.canvas.dpr, dpr);
  assert.deepEqual(cut.view, { camera_area: [960, 640], logical: [960, 640], physical: [1920, 1280],
    msaa_samples: 4, scale_factor: dpr }, 'Rust geometry/settings differ from the reference');
  assert(cut.renderer && !/swiftshader|llvmpipe|software rasterizer/i.test(cut.renderer),
    'Expected hardware WebGL2 reference renderer, not a software fallback');
  assert.deepEqual(cut.builders, { map: 'split_lean', ink: 'primitives' });
  const p = cut.public, i = cut.ink, memory = cut.wasm;
  for (const n of [p.generation, p.attempt, p.moves, p.ink_revision, i.edges, i.tips, i.edge_slots,
    i.tip_slots, i.dots, i.dot_slots, i.dot_cells, i.dot_cell_slots, i.shifted_phases, cut.frames]) {
    assert(Number.isSafeInteger(n) && n >= 0, 'Invalid public counter');
  }
  assert(p.attempt >= 1 && cut.frames > 0);
  assert.equal(typeof i.spawn, 'boolean');
  assert(i.edge_slots >= i.edges && i.tip_slots >= i.tips && i.dot_slots >= i.dots &&
    i.dot_cell_slots >= i.dot_cells, 'Invalid public ink slots');
  assert.equal(p.fullmap, cut.map !== null, 'Public state and map diagnostic disagree');
  // The known perf-only build supplies one exported Wasm memory. Refuse to
  // attribute capacity if the probe cannot resolve that scope in this page.
  assert(Number.isSafeInteger(memory.pages) && memory.pages > 0 && memory.memories === 1,
    'Expected one observed exported Wasm memory');
  assert.equal(memory.bytes, memory.pages * wasmPageBytes);
  if (baseline) {
    for (const field of ['canvas', 'view', 'renderer', 'builders']) assert.deepEqual(cut[field], baseline[field]);
    assert(cut.frames >= baseline.frames && memory.pages >= baseline.wasm.pages);
  }
}

export function validateFresh(cut, mode, generation, attempt = 1) {
  const p = cut.public;
  assert.equal(p.mode, mode);
  assert.equal(p.generation, generation);
  assert.equal(p.attempt, attempt);
  assert(position(p, [0, 0]) && idle(p) && !p.transitioning && p.pen_down, 'Expected fresh idle spawn');
  assert.equal(p.moves, 0, 'Expected a fresh move budget');
  assert.equal(p.ink_revision, 0, 'Expected a fresh ink revision');
  assert.deepEqual(p.level, mode === 'level' ? firstStep : null);
  assert.deepEqual(cut.ink, { ...emptyInk, spawn: true }, 'Expected new spawn seed and no prior trace');
}

export function validateRetry(fit, before, landing, reset) {
  for (const cut of [fit, before, landing, reset]) {
    assert.equal(cut.public.mode, 'level');
    assert.deepEqual(cut.public.level, firstStep, 'Not the shipped first level');
    assert(cut.public.fullmap && cut.public.motion === 'full' && cut.public.minimap_size === 3);
  }
  validateFresh(fit, 'level', fit.public.generation, fit.public.attempt);
  validateFresh(before, 'level', before.public.generation, before.public.attempt);
  assert.equal(before.framing, 'inspect');
  assert.equal(fit.framing, 'follow');
  assert.equal(fit.map.settled_segments, 1, 'Expected just the Level spawn sample');
  assert(before.map.pitch < fit.map.pitch, 'Inspect did not depart from the default fit');
  assert.equal(landing.framing, 'inspect');
  assert.deepEqual(projection(landing.map), projection(before.map));
  assert.equal(landing.public.generation, before.public.generation);
  assert.equal(landing.public.attempt, before.public.attempt);
  assert(position(landing.public, [1, 0]) && idle(landing.public) && landing.public.transitioning,
    'Did not observe the exact non-goal landing during the transition');
  assert.equal(landing.public.moves, firstStep.max_moves);
  assert(landing.ink.edges > 0 && landing.ink.spawn &&
    landing.map.settled_segments > before.map.settled_segments, 'Retry lacked an actual inked landing');
  validateFresh(reset, 'level', before.public.generation + 1, before.public.attempt + 1);
  assert.equal(reset.framing, 'follow');
  assert.deepEqual(reset.map, fit.map, 'Retry did not restore the fresh fullmap fit and spawn-only sample');
  assert(work(landing, reset, 'fullmap_sample', 'calls') > 0, 'Retry did not resample settled ink');
  assert(work(landing, reset, 'fullmap_terrain', 'meshes') > 0, 'Retry did not rebuild terrain');
}

export function validateClear(before, after) {
  const p = after.public;
  assert(p.mode === 'palette' && p.fullmap && idle(p) && !p.transitioning, 'Clear left the Palette view');
  assert.equal(p.generation, before.public.generation, 'Clear changed scene');
  assert.equal(p.ink_revision, before.public.ink_revision + 1, 'Expected exactly one clear');
  for (const key of ['attempt', 'cell', 'half', 'moves', 'motion', 'pen_down', 'minimap_size']) {
    assert.deepEqual(p[key], before.public[key], `Clear changed ${key}`);
  }
  assert.equal(after.framing, before.framing);
  assert.deepEqual(projection(after.map), projection(before.map));
  assert.deepEqual(after.ink, emptyInk, 'Clear did not remove all public trace and spawn seed');
  assert.equal(after.map.settled_segments, 0);
  assert(work(before, after, 'fullmap_sample', 'calls') > 0, 'Clear did not resample settled ink');
  assert(work(before, after, 'fullmap_ink', 'meshes') > 0, 'Clear did not replace settled meshes');
  assert.equal(work(before, after, 'fullmap_terrain', 'meshes'), 0, 'In-place clear rebuilt terrain');
}

export function validateDense(before, after, reference) {
  const p = after.public;
  assert(p.mode === 'palette' && p.motion === 'full' && p.fullmap && p.pen_down && idle(p));
  assert(position(p, [42, 30]), 'Dense program did not reach its expected endpoint');
  assert.equal(p.moves, before.public.moves + 1, 'Expected one committed recorded batch');
  assert.equal(p.generation, before.public.generation);
  assert.equal(after.ink.spawn, before.ink.spawn);
  assert.deepEqual(denseInventory(after.ink), { edges: 20_321, tips: 127, shifted_phases: 2 });
  assert(after.framing === 'follow' && after.map.pitch >= 9 && after.map.pitch < 10 &&
    after.map.settled_segments >= 10_000, 'Dense wide Palette projection not admitted');
  if (reference) {
    assert.deepEqual(projection(after.map), projection(reference.map));
    const seedAllowance = Number(after.ink.spawn !== reference.ink.spawn);
    assert(Math.abs(after.map.settled_segments - reference.map.settled_segments) <= seedAllowance,
      'Comparable dense samples differ by more than the spawn seed');
  }
  assert(work(before, after, 'fullmap_sample', 'calls') > 0 &&
    work(before, after, 'fullmap_ink', 'meshes') > 0 &&
    work(before, after, 'fullmap_ink', 'payload_bytes') > 0, 'Dense build lacked sampled mesh work');
}

export function validatePrivateNone(before, cut, state) {
  assert(['idle', 'recording', 'pending'].includes(state), 'Unknown None checkpoint state');
  assert(before.public.mode === 'palette' && before.public.motion === 'full' && idle(before.public));
  assert(before.public.fullmap && before.framing === 'follow');
  assert.deepEqual(cut.public, { ...before.public, motion: state === 'pending' ? 'none' : 'full',
    recording: state === 'recording',
    replaying: state === 'pending' }, 'Private work changed public state');
  for (const key of ['ink', 'map', 'framing']) {
    assert.deepEqual(cut[key], before[key], `Private work changed public ${key}`);
  }
  for (const name of ['fullmap_sample', 'fullmap_terrain', 'fullmap_ink']) {
    assert.deepEqual(stage(cut, name), stage(before, name), `Private work rebuilt ${name}`);
  }
  if (state === 'pending') {
    assert(cut.frames > before.frames && work(before, cut, 'none_work', 'calls') > 0,
      'No proof of pending None work');
  }
}

function installAdmission() {
  const a = window.__vimmerLifecycle = { blur: 0, canvasBlur: 0, hidden: 0, token: crypto.randomUUID() };
  window.addEventListener('blur', () => { if (a.armed) a.blur++; });
  window.addEventListener('blur', event => {
    if (a.armed && event.target === document.querySelector('canvas')) a.canvasBlur++;
  }, true);
  document.addEventListener('visibilitychange', () => {
    if (a.armed && document.visibilityState !== 'visible') a.hidden++;
  });
}

async function htmlHash(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(15_000) });
  assert(response.ok && response.url === url, 'Expected a direct lane-local index response');
  return hash(Buffer.from(await response.arrayBuffer()));
}

async function runPilot(browser, report) {
  const { url, phase, retries, cycles } = report.options;
  const context = await browser.newContext({ viewport, deviceScaleFactor: dpr, serviceWorkers: 'block' });
  await context.addInitScript(installProbe);
  await context.addInitScript(installAdmission);
  let pages = 0, navigations = 0;
  const pageErrors = [];
  context.on('page', () => { pages++; });
  const page = await context.newPage();
  page.on('framenavigated', f => { if (f === page.mainFrame()) navigations++; });
  page.on('pageerror', error => pageErrors.push(String(error)));
  page.on('crash', () => pageErrors.push('Chrome page crashed'));
  page.on('console', msg => { if (msg.type() === 'error') pageErrors.push(msg.text()); });
  page.setDefaultTimeout(15_000);
  const verified = await verifyPilotAssets(page, url, { 'index.html': report.assets.indexSha256,
    'vimmer.js': report.assets.jsSha256, 'vimmer_bg.wasm': report.assets.wasmSha256 });
  const index = await verified.whileLoading(page.goto(url));
  assert(index?.ok() && index.url() === url);
  await page.bringToFront();
  await verified.whileLoading(page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null,
    null, { timeout: 90_000 }));
  const loaded = verified.check();
  report.loadedAssets = { indexSha256: loaded['index.html'], jsSha256: loaded['vimmer.js'],
    wasmSha256: loaded['vimmer_bg.wasm'] };
  const canvas = page.locator('#vimmer');
  const focused = () => page.evaluate(() => document.hasFocus() && document.visibilityState === 'visible' &&
    document.activeElement === document.querySelector('#vimmer'));
  for (let i = 0; i < 3; i++) {
    await page.bringToFront();
    await canvas.click({ position: { x: 480, y: 320 } });
    await page.waitForTimeout(180);
    if (await focused()) break;
  }
  assert(await focused(), 'Could not focus the headed game canvas');
  const token = await page.evaluate(async () => {
    const module = await import('./vimmer.js');
    if (!module.perf_snapshot || ['sampler_capture_start', 'perf_live_sampler',
      'perf_compact_palette_grid_active'].some(name => name in module)) {
      throw new Error('Expected a perf-only reference build');
    }
    const a = window.__vimmerLifecycle;
    a.read = module.perf_snapshot;
    a.armed = true;
    return a.token;
  });

  let baseline;
  const read = async () => {
    const cut = await page.evaluate(expectedToken => {
      const a = window.__vimmerLifecycle, probe = window.__vimmerProbe;
      const rust = JSON.parse(a.read());
      const canvas = document.querySelector('#vimmer'), rect = canvas.getBoundingClientRect();
      const bytes = probe.memories.reduce((sum, m) => sum + m.buffer.byteLength, 0);
      const { observed_segments_n, observed_capacity_c, requested_window_anchors_q } = rust.settled_sample_shadow_census.totals;
      return { pageMs: performance.now(), frames: rust.frames, public: rust.public, ink: rust.public_ink_inventory,
        map: rust.map_view, framing: rust.map_framing, view: rust.view, renderer: probe.renderer,
        canvas: { css: [rect.width, rect.height], backing: [canvas.width, canvas.height], dpr: devicePixelRatio },
        builders: { map: rust.map_builder, ink: rust.ink_builder },
        admission: { focused: document.hasFocus(), canvasFocused: document.activeElement === canvas,
          visibility: document.visibilityState, blur: a.blur, canvasBlur: a.canvasBlur, hidden: a.hidden,
          sameDocument: a.token === expectedToken, startupError: !document.querySelector('#error').hidden,
          errors: probe.runtimeErrors },
        wasm: { bytes, pages: bytes / 65_536, memories: probe.memories.length },
        sample: { observed_segments_n, observed_capacity_c, requested_window_anchors_q },
        stages: Object.fromEntries(rust.stages.map(({ name, calls, meshes, payload_bytes, vertices, indices }) =>
          [name, { calls, meshes, payload_bytes, vertices, indices }])) };
    }, token);
    Object.assign(cut.admission, { pages, navigations, errors: [...cut.admission.errors, ...pageErrors] });
    report.lastObservation = cut;
    validateCheckpoint(cut, baseline);
    return cut;
  };
  const save = (label, cut) => { report.checkpoints.push({ label, ...cut }); return cut; };
  const at = async (label, predicate, timeout = 3500) => {
    const start = performance.now();
    do {
      const cut = await read();
      if (predicate(cut)) return save(label, cut);
      await page.waitForTimeout(pollMs);
    } while (performance.now() - start < timeout);
    assert.fail(`Did not observe ${label}; see lastObservation`);
  };
  const quiet = async (label, cut) => {
    await page.waitForTimeout(quietMs);
    const q = save(`${label}/quiet`, await read());
    assert(q.frames > cut.frames, 'No Bevy frames during quiet interval');
    for (const k of ['public', 'ink', 'map', 'framing']) assert.deepEqual(q[k], cut[k], `${label}: not settled (${k})`);
    for (const name of ['fullmap_sample', 'fullmap_terrain', 'fullmap_ink']) {
      assert.deepEqual(stage(q, name), stage(cut, name), `${label}: fullmap rebuilt during quiet interval`);
    }
    return q;
  };
  const tap = key => page.keyboard.press(key, { delay: 90 });
  const paced = async key => { await tap(key); await page.waitForTimeout(180); };
  const paste = async text => {
    await page.evaluate(value => { window.__vimmerClipboard = value; }, text);
    await tap('Control+v');
  };
  const hold = async (key, label, predicate) => {
    await page.keyboard.down(key);
    try { return await at(label, predicate); }
    finally { await page.keyboard.up(key); }
  };
  const scene = cut => cut.public.mode;
  const fresh = async (label, mode, generation) => {
    const cut = await at(label, s => scene(s) === mode && s.public.generation >= generation && idle(s.public));
    validateFresh(cut, mode, generation);
    assert(!cut.public.fullmap && cut.map === null, 'Fresh scene unexpectedly retained fullmap');
    return quiet(label, cut);
  };
  const enter = async (label, key, mode, hub) => {
    await tap(key);
    const cell = key === 'l' ? [1, 0] : [0, -1];
    await at(`${label}/hub-step`, s => scene(s) === 'hub' && position(s.public, cell) && idle(s.public));
    await tap(key);
    return fresh(label, mode, hub.public.generation + 1);
  };
  const toHub = async (label, from) => {
    const cut = await hold('Escape', label, s => scene(s) === 'hub' && idle(s.public));
    validateFresh(cut, 'hub', from.public.generation + 1);
    assert(!cut.public.fullmap && cut.map === null);
    for (const key of ['motion', 'minimap_size']) assert.equal(cut.public[key], from.public[key]);
    return quiet(label, cut);
  };
  const openMap = label => hold('i', label, s => s.public.fullmap && s.map !== null);

  baseline = save('hub/entry', await read());
  validateFresh(baseline, 'hub', baseline.public.generation);
  assert(!baseline.public.fullmap && baseline.public.minimap_size === 0 && baseline.public.motion === 'full');
  const hub = await quiet('hub/entry', baseline);
  await enter('level/entry', 'l', 'level', hub);
  for (let n = 0; n < 3; n++) await paced('i');
  const fit = await quiet('level/fit', await openMap('level/fit'));
  let level = fit;
  for (let n = 1; n <= retries; n++) {
    const label = `level/${n}`;
    await paced('\\');
    await tap('-');
    const inspect = await at(`${label}/inspect`, s => s.framing === 'inspect' && s.map.pitch < fit.map.pitch);
    const before = await quiet(`${label}/inspect`, inspect);
    await tap('l'); // Exactly one physical key dispatch, no further input to trigger retry.
    const landing = await at(`${label}/landing`, s => s.public.transitioning && idle(s.public), 1800);
    const reset = await at(`${label}/reset`, s => s.public.generation !== before.public.generation);
    validateRetry(fit, before, landing, reset);
    level = await quiet(`${label}/reset`, reset);
  }

  const preparePalette = async (label, fromHub) => {
    const visit = await enter(`${label}/entry`, 'j', 'palette', fromHub);
    assert.equal(visit.public.minimap_size, 3, 'Normal map preference was not retained');
    await openMap(`${label}/map`);
    for (let n = 0; n < 8; n++) await paced('-');
    const wide = await at(`${label}/wide`, s => s.map?.pitch >= 9 && s.map.pitch < 10);
    assert(wide.public.motion === 'full' && wide.framing === 'follow');
    validateFresh(wide, 'palette', visit.public.generation);
    assert.equal(wide.map.settled_segments, 1, 'Expected just the Palette spawn sample');
    return quiet(`${label}/wide`, wide);
  };
  const build = async (label, from, reference) => {
    await paste(dense);
    const drawn = await at(label, s => s.ink.edges >= 15_000 && idle(s.public), 20_000);
    validateDense(from, drawn, reference);
    const settled = await quiet(label, drawn);
    await verifyCopy(page, paced, dense);
    return settled;
  };
  const firstPalette = await preparePalette('palette/initial', await toHub('level/to-hub', level));
  if (phase === 'b') {
    const awaitPending = async (label, before) => {
      let recordingSeen = false;
      await paste(denseNone);
      return at(`${label}/pending`, cut => {
        // The clipboard drains a long script across updates. The authored
        // batch may still be recording before private playback starts.
        const state = cut.public.replaying ? 'pending' : cut.public.recording ? 'recording' : 'idle';
        validatePrivateNone(before, cut, state);
        if (state === 'recording' && !recordingSeen) {
          save(`${label}/recording`, cut);
          recordingSeen = true;
        }
        return state === 'pending';
      }, 20_000);
    };
    const pending = await awaitPending('none/cancel', firstPalette);
    await tap('c'); // Plain C, not the clipboard shortcut.
    const canceled = await at('none/cancel/idle', cut => {
      validatePrivateNone(firstPalette, cut, cut.public.replaying ? 'pending' : 'idle');
      return cut.frames > pending.frames && idle(cut.public);
    });
    const unchanged = await quiet('none/cancel/idle', canceled);
    validatePrivateNone(firstPalette, unchanged, 'idle');
    assert.equal(work(canceled, unchanged, 'none_work', 'calls'), 0, 'None work continued after cancel');

    const completing = await awaitPending('none/complete', unchanged);
    const committed = await at('none/complete/commit', cut => {
      if (cut.public.replaying) {
        validatePrivateNone(unchanged, cut, 'pending');
        return false;
      }
      assert(cut.frames > completing.frames, 'Completion did not follow pending work');
      validateDense(unchanged, cut);
      assert.equal(cut.public.attempt, unchanged.public.attempt);
      assert(cut.public.ink_revision > unchanged.public.ink_revision && !cut.public.transitioning);
      return true;
    }, 20_000);
    await quiet('none/complete/commit', committed);
  } else {
    const reference = await build('palette/dense', firstPalette);
    let current = reference;
    for (let n = 1; n <= cycles; n++) {
      const label = `palette/${n}`;
      const cleared = await hold('Backspace', `${label}/clear`, s => !s.ink.spawn && s.ink.edges === 0);
      validateClear(current, cleared);
      await quiet(`${label}/clear`, cleared);
      // The fixture starts at (0,0). A public pen-up return makes the rebuild's
      // geometry comparable with a fresh visit without teleporting or adding ink.
      await paste(rebase);
      const origin = await at(`${label}/rebase`, s => position(s.public, [0, 0]) && s.public.pen_down && idle(s.public));
      assert.equal(origin.public.generation, cleared.public.generation);
      assert.equal(origin.public.ink_revision, cleared.public.ink_revision);
      assert.equal(origin.public.moves, cleared.public.moves + 2);
      assert.deepEqual(origin.ink, emptyInk);
      assert.equal(origin.map.settled_segments, 0);
      const rebuilt = await build(`${label}/rebuild`, await quiet(`${label}/rebase`, origin), reference);
      const newVisit = await preparePalette(`${label}/reentry`, await toHub(`${label}/to-hub`, rebuilt));
      current = await build(`${label}/reentry/rebuild`, newVisit, reference);
    }
  }
  verified.check();
  report.finalAssets = await assets(url);
  assert.deepEqual(report.finalAssets, report.assets, 'Served assets changed during the session');
  save('final', await read());
}

const assets = async url => ({ ...await servedAssets(url), indexSha256: await htmlHash(url) });

async function main() {
  const options = lifecycleOptions(process.env);
  const output = `target/perf-lifecycle/${options.run}`;
  await mkdir('target/perf-lifecycle', { recursive: true });
  await mkdir(output); // Never overwrite a prior accepted or failed lane.
  const report = { schema: 1, scenario: `chrome-same-page-lifecycle-phase-${options.phase}`, passed: false, options,
    launch: { headless: false, channel: 'chrome', serviceWorkers: 'block', backend: 'webgl2' },
    fixture: options.phase === 'b' ? { denseNoneSha256: hash(denseNone), level: firstStep }
      : { denseSha256: hash(dense), rebaseSha256: hash(rebase), level: firstStep },
    memory: { observedScope: 'page observed exported Wasm linear capacity', wasmPageBytes,
      unmeasured: ['Rust live allocator bytes', 'JS heap/backing stores', 'process RSS',
        'render extraction and staging ownership', 'GPU allocations'] }, checkpoints: [] };
  let browser, interrupted, closing;
  const close = () => browser && (closing ??= browser.close());
  const interrupt = signal => { interrupted = signal; close()?.catch(() => {}); };
  process.once('SIGINT', interrupt);
  process.once('SIGTERM', interrupt);
  try {
    report.assets = await assets(options.url);
    const { chromium } = await import('playwright');
    assert(!interrupted);
    browser = await chromium.launch({ channel: 'chrome', headless: false, timeout: 30_000 });
    assert(!interrupted);
    report.chromeVersion = browser.version();
    await runPilot(browser, report);
    report.passed = true;
  } catch (error) {
    report.failure = String(error.stack || error);
    console.error(report.failure);
  } finally {
    try { await close(); }
    catch (error) { report.cleanup = String(error); report.passed = false; }
    process.off('SIGINT', interrupt);
    process.off('SIGTERM', interrupt);
    if (interrupted) { report.interrupted = interrupted; report.passed = false; }
    if (report.checkpoints.length) {
      report.memory.maxCheckpointPages = Math.max(...report.checkpoints.map(c => c.wasm.pages));
    }
    if (report.passed) delete report.lastObservation;
    await writeFile(`${output}/results.json`, JSON.stringify(report, null, 2) + '\n');
    console.log(`${report.passed ? 'Admitted' : 'Rejected'}: ${output}/results.json`);
    if (!report.passed) process.exitCode = 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
