// Run against a lane-local --features sampler-experiment Wasm build, never production.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import { chromium } from 'playwright';
import { servedAssets } from '../lib/build-identity.mjs';
import { launchFirefoxStock } from '../lib/firefox-driver.mjs';
import { installProbe } from '../lib/browser-probe.mjs';
import { charge, denseCrosshatch, waitForPlayback } from '../lib/browser-fixtures.mjs';
import { validateView, verifyCopy } from '../lib/perf-admission.mjs';

const url = process.env.VIMMER_URL;
assert(url, 'Set VIMMER_URL to an isolated diagnostic server');
const output = process.env.VIMMER_RESULTS || 'target/sampler-replay';
const captureOnly = process.env.VIMMER_REPLAY_CAPTURE_ONLY === '1';
const browsers = process.argv.slice(2);
assert(browsers.length && browsers.every(name => ['firefox-stock', 'chrome'].includes(name)));
const assets = await servedAssets(url);
await mkdir(output, { recursive: true });
let owner;
let interrupted;
for (const signal of ['SIGINT', 'SIGTERM'])
  process.once(signal, () => {
    if (interrupted) return;
    interrupted = signal;
    owner?.close().catch(error => console.error('Interrupted cleanup failed', error));
  });
const orders = [
  [0, 1, 2],
  [1, 2, 0],
  [2, 0, 1],
  [2, 1, 0],
  [1, 0, 2],
  [0, 2, 1],
];

function verdict(workload, trials) {
  const perTrial = trials.map(({ ms }) => {
    const [r, n, c] = ms;
    const limit = cost => Math.max(cost * 0.05, 0.05 * workload.requests);
    return workload.name === 'dense'
      ? { C: c <= 0.8 * r && c <= 0.9 * n, N: n <= 0.8 * r }
      : { C: c - r <= limit(r) && c - n <= limit(n), N: n - r <= limit(r) };
  });
  return Object.fromEntries(
    ['C', 'N'].map(arm => [
      arm,
      {
        pass: perTrial.every(pair => pair[arm]),
        passes: perTrial.filter(pair => pair[arm]).length,
        trials: perTrial.length,
      },
    ]),
  );
}

for (const name of browsers) {
  if (interrupted) break;
  const report = { name, assets, captureOnly, measured: {}, admitted: false };
  try {
    owner =
      name === 'firefox-stock'
        ? await launchFirefoxStock({ output, run: 0, headless: false })
        : await chromium.launch({ channel: 'chrome', headless: false });
    report.version = owner.version();
    const ctx = await owner.newContext({
      viewport: { width: 960, height: 640 },
      ...(name === 'chrome' ? { deviceScaleFactor: 2 } : {}),
    });
    await ctx.addInitScript(installProbe);
    if (ctx.fixtureUrl) assert.deepEqual(await servedAssets(ctx.fixtureUrl()), assets);
    const page = await ctx.newPage();
    await page.goto(url);
    await page.bringToFront();
    await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
    await page.locator('canvas').click({ position: { x: 480, y: 320 } });
    const wasmCall = (method, args = []) =>
      page.evaluate(
        async ({ method, args }) => {
          const wasm =
            window.__vimmerModule || (await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js'));
          if (document.visibilityState !== 'visible' || !document.hasFocus()) throw new Error('replay lost foreground');
          return wasm[method](...args);
        },
        { method, args },
      );
    const state = async () => JSON.parse(await wasmCall('perf_snapshot'));
    const dims = await page.evaluate(() => {
      const canvas = document.querySelector('canvas');
      const rect = canvas.getBoundingClientRect();
      return { css: [rect.width, rect.height], backing: [canvas.width, canvas.height], dpr: devicePixelRatio };
    });
    validateView({ ...dims, rust: (await state()).view }, dims.dpr, '2');
    const tap = async (key, duration = 85) => {
      await page.keyboard.press(key, { delay: duration });
      await page.waitForTimeout(280);
    };
    const paste = async text => {
      await page.evaluate(text => {
        window.__vimmerClipboard = text;
      }, text);
      await tap('Control+v');
    };
    assert.equal((await state()).public.mode, 'canvas');
    const dense = denseCrosshatch();
    const beforeDense = (await state()).public.moves;
    await paste(dense);
    await waitForPlayback(page, async () => (await state()).public, beforeDense);
    await verifyCopy(page, tap, dense);
    for (let i = 0; i < 3; i++) await tap('=');
    await wasmCall('sampler_capture_start');
    await tap('=', 1250);
    for (let i = 0; i < 8; i++) await tap('-');
    const map = await state();
    assert(map.public.fullmap && map.map_framing === 'follow' && map.map_view.settled_segments >= 10_000);
    report.admittedPitch = map.map_view.pitch;
    const script = charge(999) + 'g' + ['l', 'j', 'h', 'k'].map(k => charge(10) + k).join('') + 'g';
    await paste(script);
    await verifyCopy(page, tap, script);
    let active = await state();
    assert(active.public.replaying && active.map_framing === 'follow');
    await wasmCall('sampler_steady_begin');
    await page.waitForTimeout(3000);
    active = await state();
    assert(active.public.replaying && active.map_framing === 'follow');
    await tap('Escape');
    assert(!(await state()).public.fullmap);
    const manifest = JSON.parse(await wasmCall('sampler_capture_stop'));
    await writeFile(`${output}/${name}-manifest.json`, JSON.stringify(manifest) + '\n');
    await tap('c');
    report.oracle = manifest.oracle;
    assert.equal(manifest.oracle.find(w => w.name === 'fixed').maxRetainedBytes, 0);
    console.log(name, 'verified against independent Paths::segments', JSON.stringify(manifest.oracle));
    if (!captureOnly)
      for (const workload of manifest.oracle) {
        if (!workload.requests) continue;
        const repeat = [];
        const trials = [];
        for (const arm of [0, 1, 2]) {
          const pilotMs = await wasmCall('sampler_measure', [workload.name, arm, 1]);
          repeat[arm] = Math.max(1, Math.ceil(1300 / Math.max(pilotMs, 0.05)));
        }
        report.measured[workload.name] = { trials, verdict: null };
        for (const order of orders) {
          const ms = [],
            blocks = [];
          for (const arm of order) {
            let duration = await wasmCall('sampler_measure', [workload.name, arm, repeat[arm]]);
            if (duration < 1000) {
              repeat[arm] = Math.ceil((repeat[arm] * 1400) / Math.max(duration, 0.05));
              duration = await wasmCall('sampler_measure', [workload.name, arm, repeat[arm]]);
            }
            assert(duration >= 1000, `${workload.name}: timing block too short`);
            blocks[arm] = { duration, repeats: repeat[arm] };
            ms[arm] = duration / repeat[arm];
          }
          trials.push({ order, blocks, ms, perRequestMs: ms.map(d => d / workload.requests) });
          console.log(name, workload.name, 'R/N/C ms per replay', ms.map(d => d.toFixed(2)).join(' / '));
        }
        report.measured[workload.name].verdict = verdict(workload, trials);
        await writeFile(`${output}/${name}.json`, JSON.stringify(report, null, 2) + '\n');
      }
    assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
    await wasmCall('sampler_discard');
    report.admitted = true;
  } catch (error) {
    report.failure = String(error.stack || error);
    console.error(name, report.failure);
    process.exitCode = 1;
  } finally {
    try {
      await owner?.close();
    } catch (error) {
      report.admitted = false;
      report.cleanupFailure = String(error);
      interrupted ||= 'cleanup failure';
    }
    owner = undefined;
    await writeFile(`${output}/${name}.json`, JSON.stringify(report, null, 2) + '\n');
  }
}
if (interrupted) process.exitCode = 1;
