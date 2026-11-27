import assert from 'node:assert/strict';
import { chromium, firefox, webkit } from 'playwright';
import { installProbe } from '../lib/browser-probe.mjs';
import { resolveCheckBrowsers } from '../lib/check-browsers.mjs';

const base = new URL('/', process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const { names } = resolveCheckBrowsers(process.argv.slice(2), '1', []);

for (const name of names) {
  const engine = { chrome: chromium, firefox, webkit }[name];
  const browser = await engine.launch({ headless: true, ...(name === 'chrome' ? { channel: 'chrome' } : {}) });
  try {
    const page = await browser.newPage({ viewport: { width: 960, height: 640 } });
    const errors = [];
    const requests = new Set();
    page.on('pageerror', error => errors.push(error.message));
    page.on('request', request => requests.add(new URL(request.url()).pathname));
    await page.addInitScript(installProbe);
    await page.goto(base.href);
    assert.equal(await page.locator('h1').textContent(), 'Vimmer');
    assert.deepEqual(await page.locator('a').evaluateAll(links => links.map(link => link.getAttribute('href'))), ['/canvas']);
    assert.equal(await page.locator('vimmer-preview').count(), 0);
    assert(!requests.has('/vimmer-preview.mjs'), 'The landing page must not fetch the preview module');

    await page.goto(new URL('/guides', base).href);
    assert.equal(await page.locator('h1').textContent(), 'Vimmerscript guides');
    const cards = page.locator('.guide');
    const links = await cards.evaluateAll(links => links.map(link => ({
      script: link.querySelector('.guide-script').textContent,
      url: link.href,
    })));
    assert.equal(links.length, 10);
    for (const { script, url } of links) {
      const link = new URL(url);
      assert.equal(link.pathname, '/canvas');
      assert.equal(link.searchParams.get('start'), script);
    }

    const first = cards.first();
    await first.scrollIntoViewIfNeeded();
    const preview = first.locator('canvas');
    const hasInk = canvas => canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(Boolean);
    await page.waitForFunction(hasInk, await preview.elementHandle(), { timeout: 30000 });
    const initial = await preview.evaluate(canvas => canvas.toDataURL());
    await page.waitForFunction(([canvas, before]) => canvas.toDataURL() !== before,
      [await preview.elementHandle(), initial]);
    const finished = await preview.evaluate(async (canvas, script) => {
      const { createVmsPreview } = await import('/vimmer-preview-core.mjs');
      const reference = document.createElement('canvas');
      reference.width = canvas.width;
      reference.height = canvas.height;
      (await createVmsPreview(reference, script)).render();
      return reference.toDataURL();
    }, links[0].script);
    assert.notEqual(finished, initial);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.waitForFunction(([canvas, image]) => canvas.toDataURL() === image,
      [await preview.elementHandle(), finished]);

    const fixture = new URL('/preview-fixture.vma', base);
    // One 4-half-cell horizontal stroke: header, origin delta, then length and axis.
    await page.route(fixture.href, route => route.fulfill({ body: Buffer.from([86, 77, 65, 1, 0, 0, 13]) }));
    await page.route(new URL('/preview-fixture.vms', base).href, route => route.fulfill({ body: 'kl' }));
    for (const extension of ['vma', 'vms']) {
      await page.evaluate(extension => {
        const preview = document.createElement('vimmer-preview');
        preview.id = `fixture-${extension}`;
        preview.setAttribute('src', `/preview-fixture.${extension}`);
        document.body.append(preview);
        preview.scrollIntoView();
      }, extension);
      const canvas = page.locator(`#fixture-${extension} canvas`);
      await page.waitForFunction(hasInk, await canvas.elementHandle(), { timeout: 30000 });
    }

    const standalone = await page.evaluate(async () => {
      const { createVmsPreview, createVmaPreview } = await import('/vimmer-preview-core.mjs');
      const canvas = document.createElement('canvas');
      const opaqueColor = () => {
        const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
        const alpha = data.findIndex((channel, i) => i % 4 === 3 && channel === 255);
        return alpha < 0 ? [] : Array.from(data.slice(alpha - 3, alpha));
      };
      const source = await createVmsPreview(canvas, 'ljlk');
      source.render();
      const initial = canvas.toDataURL();
      const traceColor = opaqueColor();
      source.render(0, true);
      const penColor = opaqueColor();
      const changed = initial !== canvas.toDataURL();
      (await createVmsPreview(canvas, 'ljlk', { ink: '#123456' })).render(0, true);
      const inheritedColor = opaqueColor();
      (await createVmsPreview(canvas, 'ljlk', { ink: '#123456', pen: '#765432' })).render(0, true);
      const customPen = opaqueColor();
      const drawing = await createVmaPreview(canvas, Uint8Array.of(86, 77, 65, 1, 0, 0, 13));
      const drawingDuration = drawing.duration;
      drawing.render();
      canvas.width = 100;
      drawing.render();
      const ink = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data.some(Boolean);
      return { sourceDuration: source.duration, drawingDuration, changed, ink,
        traceColor, penColor, inheritedColor, customPen };
    });
    assert(standalone.sourceDuration > 0 && standalone.drawingDuration === 0);
    assert(standalone.changed && standalone.ink);
    assert.deepEqual(standalone.traceColor, [66, 73, 64]);
    assert.deepEqual(standalone.penColor, standalone.traceColor);
    assert.deepEqual(standalone.inheritedColor, [18, 52, 86]);
    assert.deepEqual(standalone.customPen, [118, 84, 50]);
    assert(requests.has('/vimmer_preview_engine_bg.wasm'));
    assert(!requests.has('/vimmer.js') && !requests.has('/vimmer_bg.wasm'), 'Landing previews must not fetch the game');

    // Click a real guide with an apostrophe and confirm play happened without a paste.
    const guide = cards.nth(7);
    const expected = links[7].script;
    await guide.click();
    await page.waitForURL(links[7].url);
    await page.waitForFunction(() => window.__vimmerProbe?.firstDrawMs != null, null, { timeout: 90000 });
    assert(await page.locator('#error').isHidden());
    await page.locator('#vimmer').focus();
    const deadline = Date.now() + 15000;
    let state;
    do {
      await page.keyboard.press('Control+c', { delay: 50 });
      state = await page.evaluate(() => ({ copied: window.__vimmerClipboard,
        sinceFirstDraw: performance.now() - window.__vimmerProbe.firstDrawMs }));
      if (state.copied === expected) break;
      await page.waitForTimeout(60);
    } while (Date.now() < deadline);
    assert.equal(state.copied, expected, 'Autoplay became the last copyable move');
    const delay = 500;
    assert(state.sinceFirstDraw >= delay - 30,
      `Autoplay became available after ${state.sinceFirstDraw.toFixed()} ms, expected at least ${delay} ms`);
    assert.deepEqual(errors, []);
    console.log(`${name}: PASS (10 guide links, animated and reduced-motion previews, .vms/.vma files, delayed canvas autoplay)`);
  } finally {
    await browser.close();
  }
}
