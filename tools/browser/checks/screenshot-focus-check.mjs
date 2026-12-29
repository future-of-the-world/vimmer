// Run against cargo build --features perf with Safari Remote Automation enabled.
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { installProbe } from '../lib/browser-probe.mjs';
import { launchSafari } from '../lib/safari-driver.mjs';

const output = await mkdtemp(path.join(tmpdir(), 'vimmer-screenshot-focus-'));
let browser;
try {
  browser = await launchSafari({ output, run: 0, headless: false });
  const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
  await context.addInitScript(installProbe);
  const page = await context.newPage();
  await page.goto();
  await page.bringToFront();
  await page.waitForFunction(() => window.__vimmerProbe.firstDrawMs !== null, null, { timeout: 90000 });
  await page.locator('canvas').click({ position: { x: 480, y: 320 } });
  assert(
    await page.evaluate(() => typeof window.__vimmerModule.perf_snapshot === 'function'),
    'This check requires a web build with --features perf',
  );

  const send = async edges => {
    const previousFrame = await page.evaluate(edges => {
      const frame = JSON.parse(window.__vimmerModule.perf_snapshot()).frames;
      const canvas = document.querySelector('canvas');
      for (const [type, key, code, metaKey] of edges) {
        canvas.dispatchEvent(new KeyboardEvent(type, { key, code, metaKey, bubbles: true, cancelable: true }));
      }
      return frame;
    }, edges);
    await page.waitForFunction(
      frame => JSON.parse(window.__vimmerModule.perf_snapshot()).frames > frame,
      previousFrame,
      { timeout: 5000 },
    );
  };
  const command = async key => {
    // Use explicit edges with the probe's clipboard stub: Safari WebDriver
    // can omit letter keyup events under Command, a separate missing edge.
    const code = `Key${key.toUpperCase()}`;
    await send([
      ['keydown', 'Meta', 'MetaLeft', true],
      ['keydown', key, code, true],
    ]);
    await send([
      ['keyup', key, code, true],
      ['keyup', 'Meta', 'MetaLeft', false],
    ]);
  };
  const waitForMove = moves =>
    page.waitForFunction(
      moves => {
        const state = JSON.parse(window.__vimmerModule.perf_snapshot()).public;
        return state.moves === moves && !state.moving;
      },
      moves,
      { timeout: 5000 },
    );

  await page.keyboard.press('l', { delay: 180 });
  await waitForMove(1);
  // Model the Screenshot panel swallowing Command's release without a canvas
  // blur. The first recovery key is real Safari WebDriver input.
  await send([['keydown', 'Meta', 'MetaLeft', true]]);
  await page.keyboard.press('h', { delay: 180 });
  await waitForMove(2).catch(error => {
    throw new Error('The first H press did not move after the missing Command keyup', { cause: error });
  });

  await command('c');
  await page.waitForFunction(() => window.__vimmerClipboard === 'h', null, { timeout: 5000 });
  await page.evaluate(() => {
    window.__vimmerClipboard = 'j';
  });
  await command('v');
  await waitForMove(3);
  assert(await page.locator('#error').isHidden());
  console.log(`Safari ${browser.version()}: PASS (missing Command keyup, first movement, Cmd+C/V)`);
} finally {
  try {
    await browser?.close();
  } finally {
    await rm(output, { recursive: true, force: true });
  }
}
