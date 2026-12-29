// Production-browser regression for the apostrophe ink key (no Rust diagnostic hooks).
// npm --prefix tools/browser ci; node tools/browser/checks/pen-check.mjs chrome firefox webkit
// Shipping Safari additionally needs an operator-enabled safaridriver on port 4445.
import assert from 'node:assert/strict';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium, firefox, webkit } from 'playwright';
import { installProbe } from '../lib/browser-probe.mjs';
import { resolveCheckBrowsers } from '../lib/check-browsers.mjs';
import { servedBuild } from '../lib/build-identity.mjs';
import { launchSafari } from '../lib/safari-driver.mjs';

process.chdir(fileURLToPath(new URL('../../../', import.meta.url)));
const url = process.env.VIMMER_URL || 'http://127.0.0.1:8000/canvas';
const output = path.resolve(process.env.VIMMER_RESULTS || 'target/pen-browser-checks');
const { headless, names } = resolveCheckBrowsers(process.argv.slice(2), process.env.VIMMER_HEADLESS, ['safari']);
await mkdir(output, { recursive: true });
const wasmSha256 = await servedBuild(url);
const reports = [];

// At 960x640, Canvas's fullmap Follow center is (490,335) and the
// default zoom is 16 logical px/cell. The fixture lands at (6,1).
async function inkLandmarks({ png, world = false }) {
  const bytes = Uint8Array.from(atob(png), c => c.charCodeAt(0));
  const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
  const canvas = document.createElement('canvas');
  canvas.width = bitmap.width;
  canvas.height = bitmap.height;
  const ctx = canvas.getContext('2d');
  ctx.drawImage(bitmap, 0, 0);
  bitmap.close();
  const pixel = (x, y) =>
    Array.from(
      ctx.getImageData(Math.floor((x * canvas.width) / 960), Math.floor((y * canvas.height) / 640), 1, 1).data,
    );
  if (world) {
    // Count dark scene pixels separately from the HUD. An idle blink may
    // change a few pixels, but draining the solid body would change hundreds.
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let bodyDark = 0;
    for (let y = 140; y < 430; y += 2)
      for (let x = 300; x < 600; x += 2) {
        const offset =
          (Math.floor((y * canvas.height) / 640) * canvas.width + Math.floor((x * canvas.width) / 960)) * 4;
        if (data[offset] < 100 && data[offset + 1] < 100 && data[offset + 2] < 100) bodyDark++;
      }
    const rows = (start, end) => Array.from({ length: end - start }, (_, i) => start + i);
    const paper = (x, y) => pixel(x, y)[0] > 220;
    const cardTop = rows(573, 580).find(y => paper(26, y));
    const digitTop = rows(cardTop + 1, 599).find(y => rows(31, 43).some(x => pixel(x, y)[0] < 200));
    const aboveCard = rows(550, cardTop);
    const circleBottom = aboveCard.filter(y => paper(37, y)).at(-1) ?? null;
    const insetDot = aboveCard.some(y => pixel(37, y)[0] < 100 && paper(34, y) && paper(40, y));
    return { counter: pixel(26, 585), cardTop, digitTop, circleBottom, insetDot, bodyDark };
  }
  return {
    horizontalGap: pixel(442, 351),
    verticalInk: pixel(489, 345),
    bareAxis: pixel(489, 325),
    image: [canvas.width, canvas.height],
  };
}

for (const name of names) {
  const report = { name, headless, wasmSha256, cases: [], errors: [] };
  reports.push(report);
  let browser;
  try {
    const engine = { chrome: chromium, firefox, webkit, safari: { launch: launchSafari } }[name];
    browser = await engine.launch({
      headless,
      ...(name === 'chrome' ? { channel: 'chrome' } : {}),
      ...(name === 'safari' ? { output, run: 0 } : {}),
    });
    report.version = browser.version();
    // Sample a fixed layout: browser canvas sizing under DPR emulation varies by engine.
    const context = await browser.newContext({ viewport: { width: 960, height: 640 }, deviceScaleFactor: 1 });
    await context.addInitScript(installProbe);
    const page = await context.newPage();
    page.on('pageerror', error => report.errors.push(error.message));
    const tap = async key => {
      await page.keyboard.press(key, { delay: 80 });
      await page.waitForTimeout(120);
    };
    const hold = async key => {
      // One W3C down/pause/up sequence also verifies trusted release in Safari.
      await page.keyboard.press(key, { delay: 1250 });
      await page.waitForTimeout(220);
    };
    const paste = async text => {
      await page.evaluate(text => {
        window.__vimmerClipboard = text;
      }, text);
      await tap('Control+v');
      await page.waitForTimeout(650);
    };
    const copied = async () => {
      await tap('Control+c');
      return page.evaluate(() => window.__vimmerClipboard);
    };
    const shot = async stem => {
      const destination = path.join(output, `${name}-${stem}.png`);
      await page.screenshot({ path: destination });
      return destination;
    };
    await page.setViewportSize({ width: 960, height: 640 });
    await page.goto(url, { waitUntil: 'load' });
    await page.bringToFront();
    await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
    await page.waitForTimeout(900);
    await page.locator('canvas').click({ position: { x: 480, y: 320 } });
    assert(await page.locator('#error').isHidden());
    assert.equal(await page.locator('#welcome, button:visible').count(), 0);
    const admission = await page.evaluate(async () => {
      const wasm = await import(document.querySelector('#vimmer')?.dataset.module || './vimmer.js');
      return {
        url: location.href,
        size: [innerWidth, innerHeight],
        backing: [document.querySelector('canvas').width, document.querySelector('canvas').height],
        dpr: devicePixelRatio,
        focused: document.hasFocus(),
        visibility: document.visibilityState,
        diagnosticHooks: typeof wasm.perf_snapshot !== 'undefined',
      };
    });
    assert.equal(await servedBuild(admission.url), wasmSha256, 'Fixture must serve the production Wasm');
    assert.deepEqual(admission.size, [960, 640]);
    assert.equal(admission.visibility, 'visible');
    assert(admission.focused);
    assert.equal(admission.diagnosticHooks, false, 'Exercise the production build, not a diagnostic build');
    await page.evaluate(() => {
      window.__penKeys = [];
      for (const type of ['keydown', 'keyup'])
        addEventListener(type, event => {
          if (event.code === 'Quote') window.__penKeys.push({ type, key: event.key, trusted: event.isTrusted });
        });
    });
    // A settled canvas may blink, but it must have a draw-free interval.
    // Sample without rAF polling or input, both of which can mask wake bugs.
    let parked = false;
    for (let i = 0; i < 4 && !parked; i++) {
      await page.evaluate(() => window.__vimmerProbe.beginPhase());
      await page.waitForTimeout(300);
      parked = await page.evaluate(() => window.__vimmerProbe.gl.draws === 0);
    }
    assert(parked, 'Canvas never stopped drawing');
    const initial = "'gdl'kg";
    assert(
      await page.evaluate(
        async text => (await import(document.querySelector('#vimmer').dataset.module)).queue_paste(text),
        initial,
      ),
    );
    await page.waitForTimeout(900);
    assert(await page.evaluate(() => window.__vimmerProbe.gl.draws > 0), 'Async paste did not wake Canvas');
    await page.evaluate(() => {
      window.__vimmerProbe.phase = false;
    });
    assert.equal(await copied(), initial, 'scoped script round-trip');
    await tap('e');
    const exportCard = page.locator('#drawing-export');
    await page.waitForFunction(() => document.activeElement?.id === 'download-webp');
    const actions = await page.evaluate(() =>
      [...document.querySelector('#drawing-formats').children].map(action => action.textContent),
    );
    assert.deepEqual(actions, ['Download', 'Copy']);
    if (name === 'chrome') {
      const [download] = await Promise.all([page.waitForEvent('download'), page.keyboard.press('Enter')]);
      assert.equal(download.suggestedFilename(), 'drawing.webp');
      const file = path.join(output, 'drawing.webp');
      await download.saveAs(file);
      const bytes = await readFile(file);
      assert.equal(bytes.toString('ascii', 8, 16), 'WEBPVP8X');
      assert(bytes.includes(Buffer.from('VMA ')), 'WebP embeds the compiled drawing');
    }
    await tap('l');
    await page.waitForFunction(() => document.activeElement?.id === 'copy-vms');
    const copyWidth = () => page.evaluate(() => document.querySelector('#copy-vms').offsetWidth);
    const width = await copyWidth();
    await tap('Enter');
    assert.equal(
      await page.evaluate(() => window.__vimmerClipboard),
      'j\n',
      'Copy redraws visible ink without the original inkless travel',
    );
    assert.equal(await page.evaluate(() => document.querySelector('#copy-vms').textContent), 'Copied');
    assert.equal(await copyWidth(), width);
    assert(await page.locator('#drawing-export [role=status]').isHidden());
    await page.waitForFunction(() => document.querySelector('#copy-vms').textContent === 'Copy');
    await tap('h');
    await page.waitForFunction(() => document.activeElement?.id === 'download-webp');
    await tap('Escape');
    assert(await exportCard.isHidden());
    assert(await page.evaluate(() => document.activeElement?.id === 'vimmer'));
    await shot('script-world');
    for (let i = 0; i < 3; i++) await tap('=');
    await hold('=');
    const mapShot = await shot('script-fullmap');
    const landmarks = await page.evaluate(inkLandmarks, { png: (await readFile(mapShot)).toString('base64') });
    assert(
      landmarks.horizontalGap.slice(0, 3).every(channel => channel > 120),
      `inkless travel must leave a visible gap: ${JSON.stringify(landmarks)}`,
    );
    assert(
      landmarks.verticalInk.slice(0, 3).every((channel, i) => channel + 30 < landmarks.bareAxis[i]),
      `the reversed vertical leg must draw: ${JSON.stringify(landmarks)}`,
    );
    await tap('Escape');
    const worldShot = async stem =>
      page.evaluate(inkLandmarks, { world: true, png: (await readFile(await shot(stem))).toString('base64') });
    const base = await worldShot('ink-default');
    assert(
      base.counter.slice(0, 3).every(channel => channel > 180),
      'Counter card is light',
    );
    assert(base.circleBottom !== null && base.insetDot, 'Ink dot appears inside a light circle');
    assert(
      Math.abs(base.cardTop - base.circleBottom - 1 - (base.digitTop - base.cardTop)) <= 1.5,
      `The outer circle edge mirrors the digit-to-card gap: ${JSON.stringify(base)}`,
    );
    await tap("'");
    assert.equal(await copied(), initial, 'Arming ink alone cannot replace the last copied picture');
    const armed = await worldShot('ink-armed');
    assert.deepEqual(armed.counter, base.counter, 'Counter card does not change color');
    assert.equal(armed.circleBottom, base.circleBottom, 'The light circle stays in place when ink is off');
    assert.equal(armed.insetDot, false, 'Ink dot hides when ink is off');
    assert(
      base.bodyDark > 200 && Math.abs(base.bodyDark - armed.bodyDark) < 40,
      `Vimmy stays solid when ink is armed: ${JSON.stringify({ base, armed })}`,
    );
    await tap('l');
    assert.equal(await copied(), "'l", 'Copy retains the one-shot ink modifier');
    const consumed = await worldShot('ink-consumed');
    assert.deepEqual(consumed.counter, base.counter, 'Counter card stays the same after the move');
    assert.equal(consumed.circleBottom, base.circleBottom, 'Ink indicator returns at the same height after the move');
    assert(consumed.insetDot, 'Ink dot returns inside the light circle');

    for (const program of ["'g'll'lg", "'glll'glllgg"]) {
      await paste(program);
      assert.equal(await copied(), program, 'Copy retains leg and nested-cycle ink modifiers');
    }
    await page.waitForTimeout(300);
    await page.setViewportSize({ width: 440, height: 320 });
    await page.waitForTimeout(350);
    await shot('small-note');
    await tap('g');
    await tap("'");
    await tap('g');
    await shot('small-recording-note');
    await tap('c');
    await tap('Tab');
    await shot('small-hidden');
    await tap('Tab');
    const keys = await page.evaluate(() => window.__penKeys);
    assert.equal(keys.filter(event => event.type === 'keydown' && event.trusted).length, 2);
    assert.equal(keys.filter(event => event.type === 'keyup' && event.trusted).length, 2);
    await hold('Backspace');
    await tap('e');
    const waitForEmptyCard = () =>
      page.waitForFunction(() => {
        const dialog = document.querySelector('#drawing-export');
        return dialog.open && dialog.innerText === 'There is no ink to export yet';
      });
    const waitForDismissal = () =>
      page.waitForFunction(
        () => !document.querySelector('#drawing-export').open && document.activeElement?.id === 'vimmer',
      );
    await waitForEmptyCard();
    assert(
      await page.evaluate(() => {
        const dialog = document.querySelector('#drawing-export');
        return document.activeElement === dialog && getComputedStyle(dialog).outlineStyle === 'none';
      }),
      'the empty export card keeps focus without an outline',
    );
    await tap('Escape');
    await waitForDismissal();
    await tap('e');
    await waitForEmptyCard();
    if (page.mouse) await page.mouse.click(2, 2);
    else await page.locator('body').click({ position: { x: 2, y: 2 } });
    await waitForDismissal();
    assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
    report.cases.push({ admission, landmarks, base, armed, consumed, trustedQuoteEdges: keys });
    assert.deepEqual(report.errors, []);
    report.passed = true;
    console.log(`${name}: PASS (scoped ink, literal clipboard, fixed Vimmy, centered ink dot, small HUD)`);
  } catch (error) {
    report.passed = false;
    report.error = error.stack || String(error);
    console.error(`${name}: FAIL`, report.error);
  } finally {
    await browser?.close();
    await writeFile(path.join(output, 'results.json'), JSON.stringify(reports, null, 2) + '\n');
  }
}
if (reports.some(report => !report.passed)) process.exitCode = 1;
