// Focused diagnostics: long browser observation or 20 Chrome clear/rebuild cycles.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from 'playwright';
import { combinedAdmissionDiagnostic, installProbe } from '../lib/browser-probe.mjs';
import { servedAssets } from '../lib/build-identity.mjs';
import { charge, denseCrosshatch, playbackTimeoutMs } from '../lib/browser-fixtures.mjs';
import { combinedTrialSelection } from './combined-perf.mjs';
import { validateView, verifyCopy } from '../lib/perf-admission.mjs';
import { launchSafari } from '../lib/safari-driver.mjs';
import { launchFirefoxStock } from '../lib/firefox-driver.mjs';

const name = process.argv[2];
assert(['chrome', 'firefox-stock', 'safari'].includes(name));
const { liveArm, gridTrial, combinedTrial } = combinedTrialSelection(process.env);
const admissionDiagnostic = combinedAdmissionDiagnostic(process.env, name, combinedTrial);
assert(
  !admissionDiagnostic || process.env.VIMMER_RESULTS,
  'Set a fresh VIMMER_RESULTS directory for admission diagnostics',
);
const url = process.env.VIMMER_URL;
assert(url, 'Set VIMMER_URL to a lane-local perf build');
const output = process.env.VIMMER_RESULTS || 'target/perf-closeout/browser';
const activeMs = Number(process.env.VIMMER_SAMPLE_MS || 30_000);
const idleMs = Number(process.env.VIMMER_IDLE_MS || 60_000);
const control = liveArm !== undefined || gridTrial !== undefined;
const lifecycle = !control && name === 'chrome' && process.env.VIMMER_CLOSEOUT_SCENARIO !== 'long';
const inspectMs = control ? 3000 : activeMs;
const cycles = Number(process.env.VIMMER_CLEAR_CYCLES || 20);
assert(Number.isInteger(cycles) && cycles >= 1 && cycles <= 20);
assert(activeMs >= (combinedTrial ? 8000 : 1000) && activeMs <= 60_000 && idleMs >= 1000 && idleMs <= 60_000);
await mkdir(output, { recursive: true });
const report = {
  name,
  liveArm,
  gridTrial,
  combinedTrial,
  scenario: admissionDiagnostic
    ? 'admission-diagnostic'
    : gridTrial === 'pixels'
      ? 'pixels'
      : lifecycle
        ? 'lifecycle'
        : 'long',
  assets: await servedAssets(url),
  passed: false,
  phases: {},
  cycles: [],
};
if (admissionDiagnostic) report.admissionDiagnostic = { mode: admissionDiagnostic, completed: false };
const gpuTimers = process.env.VIMMER_GPU_TIMERS === '1';
if (combinedTrial) report.measurement = { activeMs, inspectMs, gpuTimers };
const browser =
  name === 'safari'
    ? await launchSafari({ output, run: 0, headless: false })
    : name === 'firefox-stock'
      ? await launchFirefoxStock({ output, run: 0, headless: false })
      : await chromium.launch({ headless: false, channel: 'chrome' });
let page, interrupted, diagnosticClose;
const closeBrowser = () => {
  if (!admissionDiagnostic) return browser.close();
  // Export before closing on either success or rejection, including normal signal cleanup.
  return (diagnosticClose ??= (async () => {
    try {
      report.admissionDiagnostic.trace = await page?.evaluate(() => window.__vimmerProbe?.admissionDiagnostic?.trace());
    } catch {
      /* The session may be gone; do not mask the original failure. */
    }
    if (!report.admissionDiagnostic.trace) report.admissionDiagnostic.traceUnavailable = true;
    await browser.close();
  })());
};
for (const signal of ['SIGINT', 'SIGTERM'])
  process.once(signal, () => {
    if (interrupted) return;
    interrupted = signal;
    closeBrowser().catch(error => console.error('Interrupted cleanup failed:', error));
  });
const percentile = (samples, p) =>
  samples.length ? [...samples].sort((a, b) => a - b)[Math.ceil(p * samples.length) - 1] : null;
const summary = samples => ({
  count: samples.length,
  p95: percentile(samples, 0.95),
  p99: percentile(samples, 0.99),
  max: samples.length ? Math.max(...samples) : null,
  over50: samples.filter(x => x > 50).length,
});
async function runCloseout() {
  report.version = browser.version();
  const context = await browser.newContext({
    viewport: { width: 960, height: 640 },
    ...(name === 'chrome' ? { deviceScaleFactor: 2 } : {}),
  });
  await context.addInitScript(installProbe, { gpuTimers, admissionDiagnostic });
  if (context.fixtureUrl) assert.deepEqual(await servedAssets(context.fixtureUrl()), report.assets);
  page = await context.newPage();
  await page.goto(url);
  await page.bringToFront();
  await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90_000 });
  // WebDriver's first window activation can precede canvas focus. Only retry
  // during setup; any interruption inside a measured phase still rejects it.
  let focused = false;
  for (let attempt = 0; attempt < 3 && !focused; attempt++) {
    await page.bringToFront();
    await page.locator('canvas').click({ position: { x: 480, y: 320 } });
    await page.waitForTimeout(180);
    focused = await page.evaluate(() => document.hasFocus() && document.visibilityState === 'visible');
  }
  assert(focused, 'could not focus the benchmark canvas');
  if (combinedTrial) {
    report.frozenReplay = await page.evaluate(async () => {
      const wasm =
        window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
      for (const name of [
        'perf_live_sampler',
        'perf_set_live_sampler',
        'perf_compact_canvas_grid_active',
        'perf_set_compact_canvas_grid',
      ]) {
        if (typeof wasm[name] !== 'function') throw new Error(`combined trial requires ${name}`);
      }
      return typeof wasm.sampler_capture_start === 'function';
    });
    assert.equal(report.frozenReplay, false, 'combined trial excludes sampler-experiment');
  }
  if (liveArm !== undefined) {
    await page.evaluate(async arm => {
      const wasm =
        window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
      if (!wasm.perf_live_sampler) throw new Error('requires sampler-live');
      if (JSON.parse(wasm.perf_live_sampler()).enabled) throw new Error('candidate enabled by default');
      // R intentionally leaves startup defaults intact.
      if (arm === 'C') wasm.perf_set_live_sampler(true);
    }, liveArm);
  }
  const requestGrid = (enabled, startup = false) =>
    page.evaluate(
      async ([enabled, startup]) => {
        const wasm =
          window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
        if (!wasm.perf_compact_canvas_grid_active) throw new Error('requires canvas-grid-trial');
        if (startup && wasm.perf_compact_canvas_grid_active()) throw new Error('compact grid active at startup');
        if (!startup || enabled) wasm.perf_set_compact_canvas_grid(enabled);
      },
      [enabled, startup],
    );
  if (gridTrial !== undefined) await requestGrid(gridTrial === 'compact', true);
  const snapshot = (reset = false, checkpoint) =>
    page.evaluate(
      async ([reset, checkpoint]) => {
        const wasm =
          window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
        if (!wasm.perf_snapshot) throw new Error('closeout requires perf diagnostics');
        const p = window.__vimmerProbe;
        const focused = document.hasFocus(),
          visibility = document.visibilityState;
        const readRust = () => JSON.parse(wasm.perf_snapshot());
        let rust;
        // Read the cut before any reset, even when foreground admission rejects it.
        if (checkpoint) p.admissionDiagnostic.checkpoint(checkpoint, () => (rust = readRust()));
        if (!focused || visibility !== 'visible') {
          throw new Error(`closeout lost foreground (${visibility}, focused=${focused})`);
        }
        if (reset) {
          wasm.perf_reset();
          rust = undefined;
        }
        return {
          rust: rust ?? readRust(),
          live: wasm.perf_live_sampler ? JSON.parse(wasm.perf_live_sampler()) : null,
          compactGrid: wasm.perf_compact_canvas_grid_active?.() ?? null,
          wasmBytes: p.memories.reduce((n, m) => n + m.buffer.byteLength, 0),
          audio: p.audio.map(c => c.state),
          nonzeroAudio: p.nonzeroAudioBuffers,
          runtimeErrors: p.runtimeErrors,
        };
      },
      [reset, checkpoint ?? null],
    );
  const dims = await page.evaluate(() => {
    const canvas = document.querySelector('canvas');
    const rect = canvas.getBoundingClientRect();
    return { css: [rect.width, rect.height], backing: [canvas.width, canvas.height], dpr: devicePixelRatio };
  });
  validateView({ ...dims, rust: (await snapshot()).rust.view }, dims.dpr, '2');
  report.view = dims;
  const mark = async (label, readPublic = false) => {
    try {
      await page.evaluate(
        ([label, readPublic]) => {
          window.__vimmerProbe.admissionDiagnostic.checkpoint(
            label,
            readPublic ? () => JSON.parse(window.__vimmerModule.perf_snapshot()) : undefined,
          );
        },
        [label, readPublic],
      );
    } catch {
      // A failed observation must not replace the existing action or admission gate.
      (report.admissionDiagnostic.missedCheckpoints ??= []).push(label);
    }
  };
  const tap = async (key, duration = 90, checkpoint) => {
    if (checkpoint) await mark(`${checkpoint}:send`);
    await page.keyboard.press(key, { delay: duration });
    // These browser-clock marks bracket the batch, including transport latency.
    if (checkpoint) await Promise.all([page.waitForTimeout(260), mark(`${checkpoint}:returned`)]);
    else await page.waitForTimeout(260);
  };
  const paste = async text => {
    await page.evaluate(text => {
      window.__vimmerClipboard = text;
    }, text);
    await tap('Control+v');
  };
  const waitForInk = async () => {
    // Resolve the async Wasm lookup before testing the predicate on either driver.
    const deadline = Date.now() + playbackTimeoutMs;
    do {
      const s = (await snapshot()).rust;
      if (s.public_ink_inventory.edges >= 15_000 && !s.public.replaying) return;
      await page.waitForTimeout(100);
    } while (Date.now() < deadline);
    assert.fail('dense public ink did not commit');
  };
  const safariDiagnostic = admissionDiagnostic === 'safari-transition';
  const capture = async (phase, ms) => {
    const before = await snapshot(
      true,
      safariDiagnostic && phase === 'dense-active-inspect' ? 'inspect:entry' : undefined,
    );
    await page.evaluate(() => window.__vimmerProbe.beginPhase());
    await page.waitForTimeout(ms);
    const after = await snapshot(false, safariDiagnostic && phase === 'dense-active-follow' ? 'follow:end' : undefined);
    const raw = await page.evaluate(() => {
      const p = window.__vimmerProbe;
      p.phase = false;
      return {
        frames: p.frameSamples(),
        frameCount: p.frameCount,
        gl: p.gl,
        gpuMs: p.gpuMs,
        gpuTimerAvailable: p.gpuTimerAvailable,
        gpuDisjoint: p.gpuDisjoint,
        gpuError: p.gpuError,
        admission: p.admission,
      };
    });
    assert.deepEqual(after.runtimeErrors, []);
    assert.deepEqual(raw.admission, { blur: 0, hidden: 0 });
    assert.deepEqual(after.rust.view, before.rust.view);
    assert(raw.frameCount <= 8192 && raw.frameCount >= 30, 'phase trace overflow or no cadence');
    const intervals = raw.frames.slice(1).map((f, i) => f.timestamp - raw.frames[i].timestamp);
    report.phases[phase] = {
      before,
      after,
      rafIntervals: summary(intervals),
      rafCallbackWall: summary(raw.frames.map(f => f.cpuMs)),
      gpu: summary(raw.gpuMs),
      gpuTimerAvailable: raw.gpuTimerAvailable,
      gpuDisjoint: raw.gpuDisjoint,
      gpuError: raw.gpuError,
      uploadMiBPerCallback: (raw.gl.bufferDataBytes + raw.gl.bufferSubDataBytes) / raw.frameCount / 1048576,
    };
    await writeFile(`${output}/${phase}.json`, JSON.stringify(raw) + '\n');
    console.log(
      name,
      phase,
      JSON.stringify({ raf: report.phases[phase].rafIntervals, wall: report.phases[phase].rafCallbackWall }),
    );
  };

  const firefoxSetup = admissionDiagnostic === 'firefox-setup';
  const baseline = (await snapshot(false, firefoxSetup ? 'canvas:baseline' : undefined)).rust.public;
  assert.equal(baseline.mode, 'canvas');
  if (firefoxSetup) {
    // Check real key delivery in Canvas, not navigation through the retired Hub portal.
    await tap('j', 90, 'canvas:j');
    const after = (await snapshot(false, 'canvas:j:settled')).rust.public;
    assert.equal(after.mode, 'canvas');
    assert.equal(after.moves, baseline.moves + 1);
    assert.notDeepEqual(after.cell, baseline.cell);
    return;
  }
  if (!lifecycle && !control) await capture('canvas-idle', idleMs);
  const dense = denseCrosshatch();
  await paste(dense);
  await waitForInk();
  await verifyCopy(page, tap, dense);
  for (let n = 0; n < 3; n++) await tap('=');
  await tap('=', 1250);
  const zoomOut = async () => {
    for (let n = 0; n < 8; n++) await tap('-');
  };
  const terrain = s => s.rust.stages.find(s => s.name === 'fullmap_terrain');
  if (gridTrial === 'pixels') {
    await tap('Tab'); // Compare the whole canvas without transient labels.
    report.pixelPairs = [];
    const pixelPair = async label => {
      const stable = s => ({
        view: s.rust.view,
        projection: s.rust.map_view,
        public: s.rust.public,
        ink: s.rust.public_ink_inventory,
      });
      const entry = await snapshot();
      assert(entry.rust.public.fullmap && !entry.rust.public.moving && !entry.rust.public.replaying);
      assert(entry.rust.public.mode === 'canvas' && entry.rust.map_framing === 'follow');
      assert.equal(entry.compactGrid, false);
      assert(entry.rust.map_view.settled_segments > 1000, 'pixel pose must include settled ink');
      const images = [];
      for (const [suffix, arm] of [
        ['R', false],
        ['C', true],
        ['R2', false],
      ]) {
        if (suffix !== 'R') {
          await snapshot(true);
          await requestGrid(arm);
        }
        await page.waitForTimeout(250); // Settled paint, not a screenshot of the previous arm.
        const applied = await snapshot();
        assert.equal(applied.compactGrid, arm);
        assert.deepEqual(stable(applied), stable(entry));
        assert.deepEqual(applied.runtimeErrors, []);
        const mesh = terrain(applied);
        if (suffix !== 'R') {
          assert.equal(mesh.meshes, 1, 'grid switch must rebuild only its terrain once');
          assert.equal(applied.rust.stages.find(s => s.name === 'fullmap_ink').meshes, 0);
          if (arm) assert(mesh.payload_bytes <= 28_968);
          else assert(mesh.payload_bytes > 28_968);
        }
        const file = `${label}-${suffix}.png`;
        await page.screenshot({ path: `${output}/${file}` });
        const captured = await snapshot();
        assert.deepEqual(stable(captured), stable(entry));
        assert.equal(captured.compactGrid, arm);
        images.push({ file, bytes: mesh.payload_bytes });
      }
      report.pixelPairs.push({ label, pose: stable(entry), images });
    };
    await pixelPair('detail');
    await zoomOut();
    assert((await snapshot()).rust.map_view.pitch >= 9 && (await snapshot()).rust.map_view.pitch < 10);
    await pixelPair('wide');
    await paste("'flfk'");
    assert.deepEqual((await snapshot()).rust.public.half, [1, 1]);
    await pixelPair('wide-half');
    const narrow = [440, 320];
    await page.setViewportSize({ width: narrow[0], height: narrow[1] });
    // A headed browser may clamp its outer window to a larger minimum. Keep
    // the real app's exact narrow surface inside that viewport, without page
    // scaling, overriding DPR, or cropping non-matching pixels.
    const hostViewport = await page.evaluate(() => [innerWidth, innerHeight]);
    const inset = hostViewport.some((n, axis) => n !== narrow[axis]);
    if (inset) {
      assert(
        hostViewport.every((n, axis) => n >= narrow[axis]),
        'narrow fixture is not fully visible',
      );
      await page.evaluate(([width, height]) => {
        const stage = document.querySelector('main');
        stage.style.width = `${width}px`;
        stage.style.height = `${height}px`;
      }, narrow);
    }
    await zoomOut();
    const small = await snapshot();
    const canvas = await page.evaluate(() => {
      const el = document.querySelector('canvas');
      const { left, top, width, height } = el.getBoundingClientRect();
      return { origin: [left, top], css: [width, height], backing: [el.width, el.height], dpr: devicePixelRatio };
    });
    assert.deepEqual(canvas, { origin: [0, 0], css: narrow, backing: [880, 640], dpr: 2 });
    assert.deepEqual(small.rust.view.logical, narrow);
    assert.deepEqual(small.rust.view.camera_area, narrow);
    assert.deepEqual(small.rust.view.physical, canvas.backing);
    assert(small.rust.map_view.pitch < 9, 'grid-hidden pose did not reach the below-cutoff stop');
    report.narrowSurface = { hostViewport, inset, canvas };
    await pixelPair('narrow-no-grid');
  } else {
    await zoomOut();
    const first = await snapshot();
    assert(
      first.rust.public.fullmap && first.rust.map_view.pitch < 10 && first.rust.map_view.settled_segments >= 10_000,
    );
    const square = charge(999) + 'g' + ['l', 'j', 'h', 'k'].map(k => charge(10) + k).join('') + 'g';

    if (!lifecycle) {
      await paste(square);
      await verifyCopy(page, tap, square);
      if (combinedTrial) {
        const hash = text => createHash('sha256').update(text).digest('hex');
        report.denseFixture = {
          setupSha256: hash(dense),
          replaySha256: hash(square),
          cell: first.rust.public.cell,
          half: first.rust.public.half,
          ink: first.rust.public_ink_inventory,
        };
      }
      await capture('dense-active-follow', activeMs);
      const run = report.phases['dense-active-follow'];
      for (const cut of [run.before, run.after]) {
        assert(cut.rust.public.fullmap && cut.rust.public.replaying);
        assert(cut.rust.map_framing === 'follow' && cut.rust.map_view.settled_segments >= 10_000);
      }
      const sample = run.after.rust.stages.find(s => s.name === 'fullmap_sample');
      assert(sample.calls > 30 && run.uploadMiBPerCallback > 1, 'dense rebuild not admitted');
      if (gridTrial !== undefined) {
        assert(run.before.rust.map_view.pitch >= 9 && run.after.rust.map_view.pitch >= 9);
        assert.equal(run.before.compactGrid, gridTrial === 'compact');
        assert.equal(run.after.compactGrid, run.before.compactGrid);
        const mesh = terrain(run.after);
        assert.equal(mesh.meshes, sample.calls, 'unmatched terrain and sampler work');
        const bytesPerMesh = mesh.payload_bytes / mesh.meshes;
        assert(gridTrial === 'compact' ? bytesPerMesh <= 28_968 : bytesPerMesh > 1_000_000);
      }
      if (liveArm !== undefined) {
        const a = run.before.live,
          b = run.after.live;
        assert.equal(b.fault, null);
        assert.equal(b.enabled, liveArm === 'C');
        const candidateCalls = b.candidates - a.candidates;
        const referenceCalls = b.references - a.references;
        // Each admitted sample ran exactly one arm, with no fallback or shadow.
        assert.equal(candidateCalls + referenceCalls, sample.calls);
        if (liveArm === 'C') {
          assert.equal(referenceCalls, 0);
          assert(b.hits - a.hits >= sample.calls * 0.8, 'warm Follow not admitted');
          assert.equal(b.resident_bytes, 87_576);
          assert(b.max_output_bytes <= 5_604_880);
        } else {
          assert.equal(candidateCalls, 0);
          assert.equal(b.resident_bytes, 0);
        }
      }
      await tap('\\', 90, safariDiagnostic ? 'backslash' : undefined);
      await capture('dense-active-inspect', inspectMs);
      const inspect = report.phases['dense-active-inspect'];
      assert(inspect.before.rust.public.replaying && inspect.after.rust.public.replaying);
      assert.equal(inspect.after.rust.map_framing, 'inspect');
      assert.equal(inspect.after.rust.stages.find(s => s.name === 'fullmap_sample').calls, 0);
      assert(inspect.after.audio.includes('running') && inspect.after.nonzeroAudio > 0);
      if (gridTrial !== undefined) {
        assert.equal(inspect.after.compactGrid, gridTrial === 'compact');
        assert.equal(terrain(inspect.after).meshes, 0);
      }
      if (liveArm !== undefined) {
        assert.equal(inspect.before.live.resident_bytes, 0);
        assert.deepEqual(inspect.after.live, inspect.before.live);
      }
      await tap('c');
    } else {
      const expectedInk = first.rust.public_ink_inventory;
      assert(expectedInk.edges >= 15_000 && expectedInk.edge_slots >= expectedInk.edges);
      await snapshot(true);
      for (let i = 0; i < cycles; i++) {
        await tap('Backspace', 1250);
        const cleared = await snapshot();
        assert(cleared.rust.public.fullmap);
        assert.deepEqual(cleared.rust.public_ink_inventory, {
          edges: 0,
          tips: 0,
          edge_slots: 0,
          tip_slots: 0,
          dots: 0,
          dot_slots: 0,
          dot_cells: 0,
          dot_cell_slots: 0,
          shifted_phases: 0,
          spawn: false,
        });
        assert.equal(cleared.rust.map_view.settled_segments, 0);
        await paste(dense);
        await waitForInk();
        await page.waitForTimeout(180);
        const rebuilt = await snapshot();
        assert(rebuilt.rust.public.fullmap && rebuilt.rust.map_view.settled_segments >= 10_000);
        // Fresh maps have new hash seeds. Capacity can differ even when the
        // logical content matches; record it, don't use it as fixture identity.
        for (const field of ['edges', 'tips', 'shifted_phases']) {
          assert.equal(rebuilt.rust.public_ink_inventory[field], expectedInk[field]);
        }
        assert.equal(rebuilt.rust.public_ink_inventory.spawn, false);
        report.cycles.push({
          cycle: i + 1,
          cleared: cleared.wasmBytes,
          rebuilt: rebuilt.wasmBytes,
          clearedInk: cleared.rust.public_ink_inventory,
          rebuiltInk: rebuilt.rust.public_ink_inventory,
          settledSegments: rebuilt.rust.map_view.settled_segments,
        });
        console.log(name, 'clear/rebuild', i + 1, cleared.wasmBytes, rebuilt.wasmBytes);
      }
    }
  }
  assert.deepEqual((await snapshot()).runtimeErrors, []);
}

try {
  await runCloseout();
  // Existing performance analyzers require passed=true (and a long scenario).
  if (admissionDiagnostic) report.admissionDiagnostic.completed = true;
  else report.passed = true;
} catch (error) {
  report.failure = String(error.stack || error);
  console.error(report.failure);
  process.exitCode = 1;
} finally {
  try {
    await closeBrowser();
  } catch (error) {
    report.passed = false;
    report.cleanup = String(error);
    process.exitCode = 1;
  }
  await writeFile(`${output}/results.json`, JSON.stringify(report, null, 2) + '\n');
}
if (interrupted) process.exitCode = 1;
