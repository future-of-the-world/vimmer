// Production-browser regression for executable semicolons (no Rust diagnostic hooks).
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
const url = process.env.VIMMER_URL || 'http://127.0.0.1:8000/';
const output = path.resolve(process.env.VIMMER_RESULTS || 'target/pen-browser-checks');
const { headless, names } = resolveCheckBrowsers(process.argv.slice(2), process.env.VIMMER_HEADLESS, ['safari']);
await mkdir(output, { recursive: true });
const wasmSha256 = await servedBuild(url);
const reports = [];

// At 960x640, the approved fullmap default is 16 logical px/cell. Follow puts
// the player at the Palette content center (490,335). The example ends at (6,1),
// so its uninked horizontal midpoint is (442,351), and vertical ink is (489,345).
// Compare ink below the player with the bare crosshair above it: the
// translucent axis overlays the ink, so its absolute color is not the ink color.
// These are independent visible landmarks, not engine state/mutation hooks.
async function inkLandmarks({ png, world = false }) {
  const bytes = Uint8Array.from(atob(png), c => c.charCodeAt(0));
  const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
  const canvas = document.createElement('canvas');
  canvas.width = bitmap.width; canvas.height = bitmap.height;
  const ctx = canvas.getContext('2d'); ctx.drawImage(bitmap, 0, 0); bitmap.close();
  const pixel = (x, y) => Array.from(ctx.getImageData(
    Math.floor(x * canvas.width / 960), Math.floor(y * canvas.height / 640), 1, 1).data);
  // Normal Follow keeps the body at (484,240). Sample below the face;
  // after uninked right travel the stamped point is one cell (80px) left.
  if (world) return { vesselInterior: pixel(484, 255), blankReference: pixel(519, 255),
    halfInk: pixel(464, 240), halfClear: pixel(504, 240), mouthOpening: pixel(484, 248),
    mouthOutline: pixel(481, 248), permanentDot: pixel(404, 240), stampGap: pixel(444, 240),
    image: [canvas.width, canvas.height] };
  return { horizontalGap: pixel(442, 351), verticalInk: pixel(489, 345), bareAxis: pixel(489, 325),
    image: [canvas.width, canvas.height] };
}

function assertMouthOpening(mode, { mouthOpening, mouthOutline, blankReference }) {
  // At one backing pixel per CSS pixel, allow slight blending inside the tiny O.
  assert(mouthOpening.slice(0, 3).every((channel, i) => Math.abs(channel - blankReference[i]) <= 8),
    `${mode}: the O mouth must have a transparent opening`);
  assert(mouthOutline.slice(0, 3).every(channel => channel < 100),
    `${mode}: the transparent opening must still have a visible outline`);
}

for (const name of names) {
  const report = { name, headless, wasmSha256, cases: [], errors: [] };
  reports.push(report);
  let browser;
  try {
    const engine = { chrome: chromium, firefox, webkit, safari: { launch: launchSafari } }[name];
    browser = await engine.launch({ headless,
      ...(name === 'chrome' ? { channel: 'chrome' } : {}),
      ...(name === 'safari' ? { output, run: 0 } : {}) });
    report.version = browser.version();
    // Sample a fixed layout: browser canvas sizing under DPR emulation varies by engine.
    const context = await browser.newContext({ viewport: { width: 960, height: 640 }, deviceScaleFactor: 1 });
    await context.addInitScript(installProbe);
    const page = await context.newPage();
    page.on('pageerror', error => report.errors.push(error.message));
    const tap = async key => {
      await page.keyboard.press(key, { delay: 80 }); await page.waitForTimeout(120);
    };
    const hold = async key => {
      // One W3C down/pause/up sequence also verifies trusted release in Safari.
      await page.keyboard.press(key, { delay: 1250 }); await page.waitForTimeout(220);
    };
    const paste = async text => {
      await page.evaluate(text => { window.__vimmerClipboard = text; }, text);
      await tap('Control+v'); await page.waitForTimeout(650);
    };
    const copied = async () => {
      await tap('Control+c'); return page.evaluate(() => window.__vimmerClipboard);
    };
    const shot = async stem => {
      const destination = path.join(output, `${name}-${stem}.png`);
      await page.screenshot({ path: destination }); return destination;
    };
    for (const [mode, rCount] of [['full', 0], ['reduced', 1], ['none', 2]]) {
      await page.setViewportSize({ width: 960, height: 640 });
      await page.goto(url, { waitUntil: 'load' }); await page.bringToFront();
      await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
      await page.waitForTimeout(900);
      await page.locator('canvas').click({ position: { x: 480, y: 320 } });
      assert(await page.locator('#error').isHidden());
      assert.equal(await page.locator('#welcome, button').count(), 0);
      const admission = await page.evaluate(async () => {
        const wasm = await import('./vimmer.js');
        return { url: location.href, size: [innerWidth, innerHeight],
          backing: [document.querySelector('canvas').width, document.querySelector('canvas').height],
          dpr: devicePixelRatio, focused: document.hasFocus(), visibility: document.visibilityState,
          diagnosticHooks: typeof wasm.perf_snapshot !== 'undefined' };
      });
      assert.equal(await servedBuild(admission.url), wasmSha256, 'Fixture must serve the production Wasm');
      assert.deepEqual(admission.size, [960, 640]);
      assert.equal(admission.visibility, 'visible'); assert(admission.focused);
      assert.equal(admission.diagnosticHooks, false, 'Exercise the production build, not a diagnostic build');
      await page.evaluate(() => {
        window.__penKeys = [];
        for (const type of ['keydown', 'keyup']) addEventListener(type, event => {
          if (event.code === 'Semicolon') window.__penKeys.push({ type, key: event.key, trusted: event.isTrusted });
        });
      });
      for (let i = 0; i < rCount; i++) await tap('r');
      await paste('g;dl;kg');
      assert.equal(await copied(), 'r'.repeat(rCount) + 'g;dl;kg', `${mode}: literal recorded script round-trip`);
      await shot(`${mode}-script-world`);
      for (let i = 0; i < 3; i++) await tap('i');
      await hold('i');
      const mapShot = await shot(`${mode}-script-fullmap`);
      const landmarks = await page.evaluate(inkLandmarks, { png: (await readFile(mapShot)).toString('base64') });
      assert(landmarks.horizontalGap.slice(0, 3).every(channel => channel > 120),
        `${mode}: pen-up travel must leave a visible gap: ${JSON.stringify(landmarks)}`);
      assert(landmarks.verticalInk.slice(0, 3).every((channel, i) => channel + 30 < landmarks.bareAxis[i]),
        `${mode}: the vertical leg must be drawn (also rejects blank captures): ${JSON.stringify(landmarks)}`);
      await hold('o');
      await page.keyboard.down(';'); await page.waitForTimeout(80);
      await shot(`${mode}-draining`);
      await page.keyboard.up(';'); await page.waitForTimeout(350);
      assert.equal(await copied(), ';', 'Standalone physical semicolon is copyable');
      await tap('l'); assert.equal(await copied(), 'l', 'Live pen-up move has no synthetic toggle prefix');
      const emptyShot = await shot(`${mode}-inkless-vessel`);
      const empty = await page.evaluate(inkLandmarks, { world: true,
        png: (await readFile(emptyShot)).toString('base64') });
      assert.deepEqual(empty.vesselInterior, empty.blankReference,
        `${mode}: hollow interior must show the unmodified canvas, with no disk or tint`);
      assertMouthOpening(mode, empty);
      await page.keyboard.down(';'); await page.waitForTimeout(80);
      await shot(`${mode}-refilling`);
      await page.keyboard.up(';'); await page.waitForTimeout(350);
      const fullShot = await shot(`${mode}-idle-body`);
      const full = await page.evaluate(inkLandmarks, { world: true,
        png: (await readFile(fullShot)).toString('base64') });
      assert(full.vesselInterior.slice(0, 3).every(channel => channel < 100),
        `${mode}: enabling ink must refill the vessel: ${JSON.stringify(full)}`);
      // Leave the stamp behind via pen-up travel: no invisible connector may
      // appear, and the emptied vessel remains separate from the permanent dot.
      await paste(';l');
      const stampShot = await shot(`${mode}-stamp-left-behind`);
      const stamp = await page.evaluate(inkLandmarks, { world: true,
        png: (await readFile(stampShot)).toString('base64') });
      assert(stamp.permanentDot.slice(0, 3).every(channel => channel < 100),
        `${mode}: enabling ink must leave a permanent dot: ${JSON.stringify(stamp)}`);
      assert(stamp.stampGap.slice(0, 3).every(channel => channel > 120),
        `${mode}: the dot must not bridge uninked travel: ${JSON.stringify(stamp)}`);
      const keys = await page.evaluate(() => window.__penKeys);
      assert.equal(keys.filter(event => event.type === 'keydown' && event.trusted).length, 2);
      assert.equal(keys.filter(event => event.type === 'keyup' && event.trusted).length, 2);
      // Stamp under the body, then turn ink off in place. The hollow interior
      // must reveal that dark ink unchanged, rather than cover it with glass.
      await paste(';;');
      const darkShot = await shot(`${mode}-hollow-over-ink`);
      const dark = await page.evaluate(inkLandmarks, { world: true,
        png: (await readFile(darkShot)).toString('base64') });
      assert.deepEqual(dark.vesselInterior, full.vesselInterior,
        `${mode}: dark ink must remain visible through hollow Vimmy`);
      // Half-cell ink endpoint lies 40px left of the final player. Its 30px
      // round cap enters the left side of the hollow body, but not the right.
      await paste(';fl;fl');
      const halfShot = await shot(`${mode}-hollow-over-half-ink`);
      const half = await page.evaluate(inkLandmarks, { world: true,
        png: (await readFile(halfShot)).toString('base64') });
      assert(half.halfInk.slice(0, 3).every(channel => channel < 100),
        `${mode}: partial ink must show through the left side: ${JSON.stringify(half)}`);
      assert.deepEqual(half.halfClear, half.blankReference,
        `${mode}: the uninked half must remain completely transparent`);
      assertMouthOpening(mode, half);
      await paste(';'); // Restore pen down for the next relative program.
      // Nested even repeats and a preceding toggle retain relative parity when
      // G automatically closes both cycles; control-only playback moves nothing.
      await paste('g;au;su;g');
      assert.equal(await copied(), 'g;au;su;ppg', 'Automatic cycle closes preserve literal pen commands');
      await paste(';'); // Restore pen down for the small-window note fixtures.
      await page.setViewportSize({ width: 440, height: 320 });
      await page.waitForTimeout(350); await shot(`${mode}-small-note`);
      await tap('g'); await tap('u'); await tap('u'); await tap(';');
      await shot(`${mode}-small-recording-note`);
      await tap('c'); // Discard the preview without committing it.
      await tap('Tab'); await shot(`${mode}-small-hidden`); await tap('Tab');
      assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
      report.cases.push({ mode, admission, landmarks, empty, full, stamp, dark, half, trustedSemicolonEdges: keys });
    }
    assert.deepEqual(report.errors, []);
    report.passed = true;
    console.log(`${name}: PASS (Full/Reduced/None, literal clipboard, transparent hollow/O mouth, half-cell ink visibility, permanent dots without bridges, small HUD)`);
  } catch (error) {
    report.passed = false; report.error = error.stack || String(error);
    console.error(`${name}: FAIL`, report.error);
  } finally {
    await browser?.close();
    await writeFile(path.join(output, 'results.json'), JSON.stringify(reports, null, 2) + '\n');
  }
}
if (reports.some(report => !report.passed)) process.exitCode = 1;
