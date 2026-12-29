// Matched real-build map captures using public commands only. Both builds must
// use perf + ink-primitives; only the candidate enables map-layers.
import assert from 'node:assert/strict';
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { chromium, firefox, webkit } from 'playwright';
import { installProbe } from '../lib/browser-probe.mjs';
import { servedBuild, requireDistinct } from '../lib/build-identity.mjs';
import { pixelDifference } from '../lib/pixel-diff.mjs';
import { charge, denseCrosshatch, waitForPlayback } from '../lib/browser-fixtures.mjs';

const name = process.argv[2] || 'chrome';
const engine = { chrome: chromium, firefox, webkit }[name];
assert(engine, 'Expected chrome, firefox or webkit');
const output = path.resolve(process.env.VIMMER_RESULTS || 'target/map-reference');
await mkdir(output, { recursive: true });
const endpoints = [
  process.env.VIMMER_REFERENCE_URL || 'http://127.0.0.1:8001/',
  process.env.VIMMER_URL || 'http://127.0.0.1:8000/canvas',
];
const hashes = await Promise.all(endpoints.map(servedBuild));
requireDistinct(...hashes);
const browser = await engine.launch({
  headless: process.env.VIMMER_HEADLESS === '1',
  ...(name === 'chrome' ? { channel: 'chrome' } : {}),
});
const context = await browser.newContext({ viewport: { width: 960, height: 640 }, deviceScaleFactor: 2 });
await context.addInitScript(installProbe);
const page = await context.newPage();
const errors = [];
page.on('pageerror', error => errors.push(error.message));
const tap = async key => {
  await page.keyboard.press(key, { delay: 80 });
  await page.waitForTimeout(250);
};
const snapshot = () =>
  page.evaluate(async () => {
    const wasm = await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js');
    return JSON.parse(wasm.perf_snapshot());
  });
const hold = async key => {
  await page.keyboard.down(key);
  await page.waitForTimeout(1400);
  await page.keyboard.up(key);
  await page.waitForTimeout(350);
};
const paste = async text => {
  await page.evaluate(text => {
    window.__vimmerClipboard = text;
  }, text);
  await tap('Control+v');
};
const snapshots = [[], []];
const results = [];
try {
  for (let build = 0; build < endpoints.length; build++) {
    const label = build ? 'candidate' : 'reference';
    await page.goto(endpoints[build]);
    await page.bringToFront();
    await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
    await page.waitForTimeout(1000);
    await page.locator('canvas').click({ position: { x: 480, y: 320 } });
    await page.waitForFunction(
      async () => {
        const wasm = await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js');
        return JSON.parse(wasm.perf_snapshot()).public.mode === 'canvas';
      },
      null,
      { timeout: 5000 },
    );
    const capture = async fixture => {
      const state = await snapshot();
      assert.equal(state.map_builder, build ? 'split_lean' : 'shared_packed');
      assert.equal(state.ink_builder, 'primitives');
      assert.equal(state.public.mode, 'canvas');
      assert.equal(state.public.moving || state.public.recording || state.public.replaying, false);
      assert.deepEqual(state.view.logical, [960, 640]);
      assert.deepEqual(state.view.physical, [1920, 1280]);
      assert.equal(state.view.msaa_samples, 4);
      assert(await page.locator('#error').isHidden());
      const png = await page.screenshot({ path: path.join(output, `${name}-${fixture}-${label}.png`) });
      snapshots[build].push({ fixture, view: state.view, public: state.public, framing: state.map_framing, png });
    };
    const pasteAndSettle = async text => {
      const beforeMoves = (await snapshot()).public.moves;
      await paste(text);
      await waitForPlayback(page, async () => (await snapshot()).public, beforeMoves);
    };
    // Closed cardinal/diagonal/half-phase crossings leave the same public pose.
    const sparse =
      'g' +
      charge(3) +
      'l' +
      charge(3) +
      'h' +
      charge(3) +
      'k' +
      charge(6) +
      'j' +
      charge(3) +
      'k' +
      charge(3) +
      ';kl;' +
      charge(3) +
      ';hj;' +
      'f;hk;f;jl;f;kl;f;hj;g';
    await pasteAndSettle(sparse);
    await tap('Control+c');
    assert.equal(await page.evaluate(() => window.__vimmerClipboard), sparse);
    await capture('normal-sparse');
    for (let i = 0; i < 3; i++) await tap('=');
    await hold('=');
    await capture('fullmap-sparse-default');
    for (let i = 0; i < 8; i++) await tap('-');
    await capture('fullmap-sparse-wide');
    await tap('\\');
    await tap('ArrowLeft');
    await capture('fullmap-sparse-inspect');
    await hold('Backspace');
    await capture('fullmap-cleared');
    const dense = denseCrosshatch();
    await pasteAndSettle(dense);
    await tap('Control+c');
    assert.equal(await page.evaluate(() => window.__vimmerClipboard), dense);
    await capture('fullmap-dense-boundary-inspect');
    await tap('\\');
    await capture('fullmap-dense-follow');
    for (let i = 0; i < 4; i++) await tap('=');
    await capture('fullmap-dense-detail');
    assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
  }
  for (let i = 0; i < snapshots[0].length; i++) {
    const [a, b] = [snapshots[0][i], snapshots[1][i]];
    assert.equal(a.fixture, b.fixture);
    assert.deepEqual(a.view, b.view);
    assert.deepEqual(a.public, b.public);
    assert.equal(a.framing, b.framing);
    assert.equal(a.public.fullmap, a.fixture.startsWith('fullmap-'));
    const difference = await page.evaluate(pixelDifference, [a.png.toString('base64'), b.png.toString('base64')]);
    const { png: _, ...state } = a;
    results.push({ ...state, ...difference });
    console.log(name, a.fixture, difference);
  }
  assert.deepEqual(errors, []);
} finally {
  await writeFile(
    path.join(output, `${name}-results.json`),
    JSON.stringify({ browser: name, version: browser.version(), hashes, results, errors }, null, 2) + '\n',
  );
  await browser.close();
}
assert(
  results.length === 8 && results.every(result => result.pixels === 0),
  'Map reference pixels differ: investigate without relaxing fidelity.',
);
