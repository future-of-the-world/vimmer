// Browser observations use normal gameplay controls; optional Rust hooks only read or configure diagnostics.
// npm --prefix tools/browser ci; ./tools/browser/node_modules/.bin/playwright install firefox webkit
// npm --prefix tools/browser run check -- chrome firefox webkit
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { servedAssets } from '../lib/build-identity.mjs';
import {
  checkPageErrors,
  validateAnchorOverlap,
  validatePhase,
  validateView,
  verifyCopy,
} from '../lib/perf-admission.mjs';
import os from 'node:os';
import path from 'node:path';
import { chromium, firefox, webkit } from 'playwright';
import { installProbe } from '../lib/browser-probe.mjs';
import { charge, denseCrosshatch, waitForPlayback } from '../lib/browser-fixtures.mjs';
import { resolveCheckBrowsers } from '../lib/check-browsers.mjs';
import { launchSafari } from '../lib/safari-driver.mjs';
import { launchFirefoxStock } from '../lib/firefox-driver.mjs';
import { fileURLToPath } from 'node:url';

process.chdir(fileURLToPath(new URL('../../../', import.meta.url)));
const url = process.env.VIMMER_URL || 'http://127.0.0.1:8000/canvas';
const output = path.resolve(process.env.VIMMER_RESULTS || 'target/browser-checks');
const runs = Number(process.env.VIMMER_RUNS || 3);
const sampleMs = Number(process.env.VIMMER_SAMPLE_MS || 8000);
const idleMs = Number(process.env.VIMMER_IDLE_MS || sampleMs);
const { headless, names } = resolveCheckBrowsers(process.argv.slice(2), process.env.VIMMER_HEADLESS, [
  'safari',
  'firefox-stock',
]);
const navigatingPages = new WeakSet();
let currentTrial = 0;
const requirePerf = process.env.VIMMER_REQUIRE_PERF === '1';
const anchorOverlap = process.env.VIMMER_ANCHOR_OVERLAP;
assert(Number.isInteger(runs) && runs > 0 && runs <= 10);
assert(sampleMs >= 1000 && sampleMs <= 60000);
assert(idleMs >= 1000 && idleMs <= 60000);
if (anchorOverlap !== undefined) {
  assert(
    requirePerf && ['on', 'off', 'paired'].includes(anchorOverlap),
    'VIMMER_ANCHOR_OVERLAP requires perf and must be on, off or paired',
  );
  if (anchorOverlap === 'paired') {
    assert(
      runs % 2 === 0 && !headless && !names.includes('safari'),
      'Paired overlap needs even trial counts, headed browsers and the full fixture',
    );
  }
}
// Adjacent independent trials; reverse order for every second pair.
const overlapEnabled = () =>
  anchorOverlap === 'on' || (anchorOverlap === 'paired' && [1, 2].includes(currentTrial % 4));
await mkdir(output, { recursive: true });
const assets = await servedAssets(url);
const buildSha256 = assets.wasmSha256;
let interrupted;
let activeBrowser;
for (const signal of ['SIGINT', 'SIGTERM'])
  process.once(signal, () => {
    if (interrupted) return;
    interrupted = signal;
    // Classic WebDriver is an external process: Node exiting alone does not
    // delete its session. Close the owned browser, then let finally retain results.
    activeBrowser?.close().catch(error => console.error('Interrupted cleanup failed:', error));
  });

function percentile(values, fraction) {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted.length ? sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * fraction) - 1)] : null;
}
function distribution(values) {
  return {
    count: values.length,
    p50: percentile(values, 0.5),
    p95: percentile(values, 0.95),
    p99: percentile(values, 0.99),
    max: values.length ? Math.max(...values) : null,
    over50ms: values.filter(value => value > 50).length,
  };
}

async function startup(page, report) {
  await checkPageErrors(page, report);
  navigatingPages.add(page);
  await page.goto(url, { waitUntil: 'load' });
  await page.bringToFront();
  await page.waitForFunction(
    () => window.__vimmerProbe?.firstDrawMs !== null && window.__vimmerProbe?.firstDrawMs !== undefined,
    null,
    { timeout: 90000 },
  );
  navigatingPages.delete(page);
  assert.equal(await page.locator('#error').isHidden(), true);
  assert.equal(await page.locator('#welcome, button:visible').count(), 0);
  const result = await page.evaluate(() => {
    const p = window.__vimmerProbe;
    return {
      firstDrawMs: p.firstDrawMs,
      instantiatedMs: p.instantiatedMs,
      renderer: p.renderer,
      userAgent: navigator.userAgent,
      devicePixelRatio,
      resources: performance
        .getEntriesByType('resource')
        .filter(entry => /vimmer\.(js)|vimmer_bg\.wasm/.test(entry.name))
        .map(entry => ({
          name: entry.name.split('/').at(-1),
          transferSize: entry.transferSize,
          encodedBodySize: entry.encodedBodySize,
          decodedBodySize: entry.decodedBodySize,
          responseEnd: entry.responseEnd,
        })),
    };
  });
  await page.waitForTimeout(1200); // Exclude shader/pipeline warmup from steady-state phases.
  await page.locator('canvas').click({ position: { x: 480, y: 320 } });
  result.renderView = await page.evaluate(
    async overlap => {
      const wasm =
        window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
      if (overlap !== null) wasm.perf_set_anchor_overlap(overlap);
      const canvas = document.querySelector('canvas');
      const rect = canvas.getBoundingClientRect();
      return {
        css: [rect.width, rect.height],
        backing: [canvas.width, canvas.height],
        rust: wasm.perf_snapshot ? JSON.parse(wasm.perf_snapshot()).view : null,
      };
    },
    anchorOverlap === undefined ? null : overlapEnabled(),
  );
  if (anchorOverlap !== undefined) result.anchorOverlap = overlapEnabled();
  validateView(result.renderView, result.devicePixelRatio, process.env.VIMMER_DPR);
  if (requirePerf) assert(result.renderView.rust, 'Diagnostic attribution requires a perf build');
  await checkPageErrors(page, report);
  return result;
}

async function phase(page, name, action) {
  const before = await page.evaluate(async () => {
    const wasm =
      window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
    wasm.perf_reset?.();
    window.__vimmerProbe.beginPhase();
    return wasm.perf_snapshot ? JSON.parse(wasm.perf_snapshot()) : null;
  });
  if (action) await action();
  else await page.waitForTimeout(name.endsWith('-idle') || name.endsWith('-settled') ? idleMs : sampleMs);
  const raw = await page.evaluate(async () => {
    const p = window.__vimmerProbe;
    p.phase = false;
    const wasm =
      window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
    return {
      frames: p.frameSamples(),
      droppedFrames: Math.max(0, p.frameCount - 8192),
      gl: p.gl,
      gpuMs: p.gpuMs,
      gpuTimerAvailable: p.gpuTimerAvailable,
      gpuError: p.gpuError,
      gpuDisjoint: p.gpuDisjoint,
      rust: wasm.perf_snapshot ? JSON.parse(wasm.perf_snapshot()) : null,
      maxWasmBytes: p.maxWasmBytes,
      audio: p.audio.map(context => context.state),
      nonzeroAudioBuffers: p.nonzeroAudioBuffers,
      visibility: document.visibilityState,
      focused: document.hasFocus(),
      admission: p.admission,
      runtimeErrors: p.runtimeErrors,
    };
  });
  const intervals = raw.frames.slice(1).map((frame, index) => frame.timestamp - raw.frames[index].timestamp);
  const result = {
    name,
    rafIntervalMs: distribution(intervals),
    // Historical field retained for old analysis consumers; both are wall time,
    // not CPU execution/utilization. Prefer the accurately named field.
    rafCallbackCpuMs: distribution(raw.frames.map(frame => frame.cpuMs)),
    rafCallbackWallMs: distribution(raw.frames.map(frame => frame.cpuMs)),
    maxWasmMiB: raw.maxWasmBytes / 1048576,
    droppedFrames: raw.droppedFrames,
    gl: raw.gl,
    gpuElapsedMs: distribution(raw.gpuMs),
    gpuTimerAvailable: raw.gpuTimerAvailable,
    gpuError: raw.gpuError,
    gpuDisjoint: raw.gpuDisjoint,
    rust: raw.rust,
    audio: raw.audio,
    nonzeroAudioBuffers: raw.nonzeroAudioBuffers,
    visibility: raw.visibility,
    focused: raw.focused,
    admission: raw.admission,
    runtimeErrors: raw.runtimeErrors,
  };
  raw.before = before;
  await writeFile(
    path.join(output, `${page.context().browser().browserType().name()}-${currentTrial + 1}-${name}.json`),
    JSON.stringify(raw) + '\n',
  );
  // An initialized, settled sheet can stay parked for the entire sample.
  // Keep requiring frames for workloads that exercise input or playback.
  if (!['canvas-idle', 'dense-fullmap-settled'].includes(name)) {
    assert(result.rafIntervalMs.count > 0, `${name}: no rendered callbacks`);
  }
  if (result.rafIntervalMs.count < 100)
    result.sampleWarning = 'Few frames: tail percentiles are descriptive, not stable estimates.';
  result.before = before;
  result.admissionVerified = validatePhase(name, before, raw, requirePerf);
  if (anchorOverlap !== undefined) validateAnchorOverlap(name, before, raw.rust, overlapEnabled());
  return result;
}

async function exercise(page, browserName, report) {
  const screenshot = async name => {
    assert.equal(await page.locator('#error').isHidden(), true);
    await page.screenshot({ path: path.join(output, `${browserName}-${name}.png`) });
  };
  const tap = async key => {
    await page.keyboard.press(key, { delay: 80 });
    await page.waitForTimeout(300);
  };
  const hold = async key => {
    await page.keyboard.down(key);
    await page.waitForTimeout(1400);
    await page.keyboard.up(key);
    await page.waitForTimeout(900);
  };
  const paste = async text => {
    await page.evaluate(text => {
      window.__vimmerClipboard = text;
    }, text);
    await tap('Control+v'); // Avoid OS-reserved Meta chords in WebDriver automation.
  };
  const publicState = () =>
    page.evaluate(async () => {
      const wasm =
        window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
      return wasm.perf_snapshot ? JSON.parse(wasm.perf_snapshot()).public : null;
    });
  const phases = (report.phases ||= []);
  const record = result => {
    result.trial = currentTrial + 1;
    phases.push(result);
    console.log(browserName, JSON.stringify(result));
  };
  const initial = await publicState();
  if (initial) assert.equal(initial.mode, 'canvas');
  await screenshot('canvas');
  record(await phase(page, 'canvas-idle'));
  if (browserName === 'safari') {
    (report.limitations ||= []).push(
      'Basic Canvas scope only: Safari WebDriver did not reliably deliver the shortcut/edge sequence needed for the dense fixture.',
      'No Safari dense-performance or recording/clipboard acceptance claim.',
    );
    return phases;
  }
  for (const key of ['g', 'd', 'l', 'k', 'g', 'f', 'l']) await tap(key);
  await verifyCopy(page, tap, 'fl');
  await paste('f j');
  await page.waitForTimeout(500);
  await screenshot('recording-half-paste');
  for (const key of [';', 'k', 'l']) await tap(key);
  await verifyCopy(page, tap, 'fj'); // The directions must not move until the close.
  await tap(';');
  await verifyCopy(page, tap, ';kl;');
  for (const key of [';', 'h', 'j']) await tap(key);
  // Exercise the window-level blur handoff even if the canvas stays focused.
  await page.evaluate(() => window.dispatchEvent(new Event('blur')));
  await tap(';');
  await tap('c'); // A new opener after blur is cancellable.
  await verifyCopy(page, tap, ';kl;');
  await hold('Backspace');

  // Half-cell crosshatch over 84x60 cells, 579 segments in one recorded batch.
  const dense = denseCrosshatch();
  const beforeDense = await publicState();
  await paste(dense);
  if (beforeDense) await waitForPlayback(page, publicState, beforeDense.moves);
  else await page.waitForTimeout(210_000); // Production has no diagnostics; the fixture takes about 170 seconds.
  await verifyCopy(page, tap, dense);
  for (let n = 0; n < 3; n++) await tap('=');
  await hold('=');
  for (let n = 0; n < 8; n++) await tap('-'); // Furthest local zoom; keep the full crosshatch visible.
  await screenshot('dense-fullmap');
  record(await phase(page, 'dense-fullmap-settled'));
  // Keep playback alive through long Follow + Inspect windows, without changing
  // movement timing or the admitted scene. This is only a public script fixture.
  const active = charge(999) + 'g' + ['l', 'j', 'h', 'k'].map(key => charge(10) + key).join('') + 'g';
  await paste(active);
  await verifyCopy(page, tap, active);
  record(await phase(page, 'dense-fullmap-active-follow'));
  await screenshot('dense-fullmap-active');
  await tap('\\');
  record(await phase(page, 'dense-fullmap-active-inspect'));
  await tap('c');
  record(
    await phase(page, 'dense-fullmap-inspect-pan', async () => {
      for (const key of ['ArrowLeft', 'ArrowUp']) {
        await page.keyboard.down(key);
        await page.waitForTimeout(sampleMs / 2);
        await page.keyboard.up(key);
      }
    }),
  );
  await tap('Tab');
  await screenshot('fullmap-hidden');
  await tap('Tab');
  for (const key of [';', 'h', 'j', ';']) await tap(key);
  await verifyCopy(page, tap, ';hj;');
  record(
    await phase(page, 'dense-fullmap-exit', async () => {
      await tap('Escape');
      await page.waitForTimeout(500);
    }),
  );
  await screenshot('dense-normal-exit');
  await paste(active);
  record(await phase(page, 'dense-normal-active'));
  await tap('c');
  await screenshot('dense-normal-active');
  // Setup above checks Backspace; this final clear exercises forward Delete.
  await hold('Delete');
  await screenshot('cleared');
  await page.setViewportSize({ width: 440, height: 320 });
  await page.waitForTimeout(500);
  await screenshot('small-canvas');
  assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
  return phases;
}

const reports = [];
for (const name of names) {
  if (interrupted) break;
  const engine = {
    chrome: chromium,
    firefox,
    'firefox-stock': { launch: launchFirefoxStock },
    webkit,
    safari: { launch: launchSafari },
  }[name];
  const report = {
    name,
    headless,
    viewport: [960, 640],
    buildSha256,
    assets,
    sampleMs,
    idleMs,
    requirePerf,
    anchorOverlap,
    host: { platform: os.platform(), release: os.release(), arch: os.arch(), cpu: os.cpus()[0]?.model },
    runs: [],
    errors: [],
    teardownDiagnostics: [],
  };
  reports.push(report);
  for (let run = 0; run < runs; run++) {
    if (interrupted) break;
    currentTrial = run;
    let browser;
    let page;
    try {
      browser = await engine.launch({
        headless,
        ...(['safari', 'firefox-stock'].includes(name) ? { output, run } : {}),
        ...(name === 'chrome' ? { channel: 'chrome' } : {}),
      });
      activeBrowser = browser;
      if (interrupted) throw new Error(`Observation interrupted (${interrupted})`);
      report.version = browser.version();
      report.provenance = browser.provenance || {
        transport: 'Playwright',
        distribution:
          name === 'firefox'
            ? 'Playwright-patched Firefox (not installed stock Firefox)'
            : name === 'chrome'
              ? 'installed Chrome channel'
              : 'Playwright WebKit (not Safari)',
      };
      if (report.provenance.transport === 'W3C WebDriver' && run === 0) {
        (report.limitations ||= []).push(
          'Classic-WebDriver adapter has no console event stream; probe page errors/rejections are checked.',
          'Generated diagnostic HTML changes startup loading; do not compare startup across transports.',
        );
      }
      const context = await browser.newContext({
        viewport: { width: 960, height: 640 },
        ...(process.env.VIMMER_DPR ? { deviceScaleFactor: Number(process.env.VIMMER_DPR) } : {}),
      });
      await context.addInitScript(installProbe, { gpuTimers: process.env.VIMMER_GPU_TIMERS === '1' });
      if (context.fixtureUrl) {
        assert.deepEqual(
          await servedAssets(context.fixtureUrl()),
          assets,
          'WebDriver fixture must serve the identified JS and Wasm bytes',
        );
      }
      page = await context.newPage();
      page.on('pageerror', error => report.errors.push(error.message));
      page.on('console', message => {
        if (message.type() !== 'error') return;
        const text = message.text();
        if (navigatingPages.has(page) && /InvalidStateError.*Navigated away from page/.test(text)) {
          report.teardownDiagnostics.push(text);
        } else report.errors.push(text);
      });
      const cold = await startup(page, report);
      report.runs.push(cold);
      console.log(name, `startup ${run + 1}`, JSON.stringify(cold));
      if (run === 0 || anchorOverlap === 'paired' || process.env.VIMMER_EXERCISE_ALL === '1') {
        await exercise(page, name, report);
      }
      await checkPageErrors(page, report);
    } catch (error) {
      report.errors.push(error.stack || String(error));
      if (page) {
        report.failurePage = await page
          .evaluate(() => ({
            url: location.href,
            error: document.querySelector('#error')?.textContent,
            probeErrors: window.__vimmerProbe?.runtimeErrors,
            firstDrawMs: window.__vimmerProbe?.firstDrawMs,
            instantiatedMs: window.__vimmerProbe?.instantiatedMs,
            visibility: document.visibilityState,
            focused: document.hasFocus(),
            canvasSize: [document.querySelector('canvas')?.width, document.querySelector('canvas')?.height],
          }))
          .catch(() => null);
        await page.screenshot({ path: path.join(output, `${name}-failure.png`) }).catch(() => {});
      }
      break;
    } finally {
      try {
        if (browser) await browser.close();
      } catch (error) {
        report.errors.push(`Browser cleanup failed: ${error.stack || error}`);
        interrupted ||= 'cleanup failure'; // Never launch another session over a leaked one.
      }
      activeBrowser = undefined;
      await writeFile(path.join(output, 'results.json'), JSON.stringify(reports, null, 2) + '\n');
    }
  }
  report.startupFirstDrawMs = distribution(report.runs.map(run => run.firstDrawMs));
  report.audioSchedulingObserved =
    report.phases?.some(phase => phase.nonzeroAudioBuffers > 0 && phase.audio.includes('running')) || false;
  if (!report.audioSchedulingObserved)
    (report.limitations ||= []).push('Audio scheduling not observed; this is not an audio pass.');
  report.passed = report.errors.length === 0 && report.runs.length === runs;
  report.performanceAdmitted =
    !headless &&
    report.passed &&
    Boolean(report.phases?.length) &&
    report.phases.every(phase => phase.admissionVerified);
  if (!report.performanceAdmitted)
    (report.limitations ||= []).push(
      headless
        ? 'Headless smoke only; use VIMMER_HEADLESS=0 for foreground performance measurements.'
        : 'No fully diagnostic, admitted performance result; production smoke is not comparable attribution.',
    );
  console.log(name, report.passed ? 'PASS (screenshots still need visual review)' : 'FAILED', report.errors);
}
await writeFile(path.join(output, 'results.json'), JSON.stringify(reports, null, 2) + '\n');
if (interrupted || reports.some(report => !report.passed)) process.exitCode = 1;
