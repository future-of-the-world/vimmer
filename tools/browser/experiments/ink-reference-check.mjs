// Compare two real builds using public input and exact screenshot pixels.
// Reference must be the prior union builder, served separately (default :8001).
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
const output = path.resolve(process.env.VIMMER_RESULTS || 'target/ink-reference');
await mkdir(output, { recursive: true });
const endpoints = [
  ['reference', process.env.VIMMER_REFERENCE_URL || 'http://127.0.0.1:8001/'],
  ['candidate', process.env.VIMMER_URL || 'http://127.0.0.1:8000/canvas'],
];
const hashes = await Promise.all(endpoints.map(([, url]) => servedBuild(url)));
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
const fixtures = [
  ['spawn', ''],
  [
    'caps-crossings',
    'g' + charge(3) + 'l' + charge(3) + 'h' + charge(3) + 'k' + charge(6) + 'j' + charge(3) + 'k' + 'g',
  ],
  ['half-phases', 'gflfkfhfjflflfkfkfhfhfjfjg'],
  ['diagonals', 'g' + charge(3) + ';kl;' + charge(3) + ';hj;' + 'f;hk;f;jl;f;kl;f;hj;g'],
  ['dense', denseCrosshatch()],
];
const results = [];
try {
  for (const [fixture, program] of fixtures) {
    const shots = [];
    const views = [];
    for (const [build, url] of endpoints) {
      await page.goto(url);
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
      if (program) {
        const beforeMoves = (await snapshot()).public.moves;
        await page.evaluate(program => {
          window.__vimmerClipboard = program;
        }, program);
        await tap('Control+v');
        await waitForPlayback(page, async () => (await snapshot()).public, beforeMoves);
        await tap('Control+c');
        assert.equal(await page.evaluate(() => window.__vimmerClipboard), program);
      }
      await tap('Tab');
      assert(await page.locator('#error').isHidden());
      views.push(await snapshot());
      assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
      shots.push(await page.screenshot({ path: path.join(output, `${name}-${fixture}-${build}.png`) }));
    }
    assert.equal(views[0].ink_builder, 'lyon_union');
    assert.equal(views[1].ink_builder, 'primitives');
    assert.deepEqual(views[0].public, views[1].public, 'Both builds must admit the same public state');
    for (const snapshot of views) {
      assert.equal(snapshot.public.mode, 'canvas');
      assert.equal(snapshot.public.moving || snapshot.public.recording || snapshot.public.replaying, false);
      assert.deepEqual(snapshot.view.logical, [960, 640]);
      assert.deepEqual(snapshot.view.physical, [1920, 1280]);
      assert.equal(snapshot.view.msaa_samples, 4);
    }
    assert.deepEqual(views[0].view, views[1].view);
    const difference = await page.evaluate(
      pixelDifference,
      shots.map(image => image.toString('base64')),
    );
    results.push({ fixture, view: views[0].view, public: views[0].public, ...difference });
    console.log(name, fixture, difference);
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
  results.every(result => result.pixels === 0),
  'Reference pixels differ: investigate; do not relax the fidelity gate.',
);
