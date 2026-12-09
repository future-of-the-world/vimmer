import assert from 'node:assert/strict';
import { chromium, devices } from 'playwright';
import { checkCanvasGestures } from '../lib/canvas-gestures.mjs';
import { checkMobilePlaybackSpeed } from '../lib/canvas-playback.mjs';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const desktop = 'https://vimmer.dev';
const gallery = 'https://vimmers.dev';
const manifestResponse = await fetch(new URL('/asset-manifest.json', base));
assert(manifestResponse.ok);
const assets = await manifestResponse.json();
const handoff = assets['drawing-handoff.mjs'];
const previewEngine = assets['vimmer_preview_engine.js'];
assert(handoff && previewEngine);
const browser = await chromium.launch({ channel: 'chrome', headless: true });
async function openContext(options) {
  const context = await browser.newContext(options);
  await context.addInitScript(() => {
    window.addEventListener('message', event => {
      if (event.data?.type === 'drawing') window.receivedDrawing = event.data.drawing;
    });
  });
  // Run on distinct production origins without hitting either public deployment.
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== desktop && url.origin !== gallery) return route.abort();
    if (url.pathname === '/large-drawing-test' && url.origin === desktop) {
      return route.fulfill({ contentType: 'text/html', body: `
        <button data-shape="wide">Send large drawing</button>
        <button data-shape="dense">Send dense drawing</button>
        <button data-shape="diamond">Send diamond</button>
        <button data-shape="scaled-diamond">Send scaled diamond</button>
        <script type="module">
          import { galleryPage, sendDrawing } from '${handoff}';
          import init, { compile_vms } from '${previewEngine}';
          function dots(dense) {
            // Canonical VMA with 3,000 dots, in a row or packed into a rectangle.
            const bytes = new Uint8Array(4 + 3000 * 3);
            bytes.set([86, 77, 65, 1]);
            let x = 0, y = 0;
            for (let i = 0; i < 3000; i++) {
              const u = dense ? Math.floor(i / 50) : i * 2;
              const v = dense ? i % 50 : 0;
              const zigzag = n => n >= 0 ? 2 * n : -2 * n - 1;
              bytes[4 + i * 3] = zigzag(u - x);
              bytes[5 + i * 3] = zigzag(v - y);
              x = u; y = v;
            }
            return bytes;
          }
          for (const button of document.querySelectorAll('button')) {
            button.onclick = () => {
              let length;
              sendDrawing(galleryPage, async () => {
                const shape = button.dataset.shape;
                let bytes;
                if (shape.endsWith('diamond')) {
                  await init();
                  const charge = shape === 'diamond' ? 'a' : 'd';
                  bytes = compile_vms(\`\${charge}(kl)\${charge}(jl)\${charge}(hj)\${charge}(hk)\`);
                } else {
                  bytes = dots(shape === 'dense');
                }
                length = bytes.byteLength;
                return { kind: 'vma', data: bytes.buffer };
              }).then(() => { document.body.dataset.sent = length; });
            };
          }
        </script>` });
    }
    const pathname = url.origin === gallery && url.pathname === '/' ? '/vimmers' : url.pathname;
    const response = await route.fetch({ url: new URL(pathname + url.search, base).href });
    await route.fulfill({ response });
  });
  return context;
}

try {
  const context = await openContext();
  const samples = await context.newPage();
  await samples.goto(gallery);
  await samples.getByRole('button', { name: 'Find', exact: true }).click();
  await samples.getByRole('textbox', { name: 'Find by name' }).fill('vimmy');
  await samples.getByRole('listitem', { name: 'vimmy', exact: true }).click();
  const [canvas] = await Promise.all([
    samples.waitForEvent('popup'), samples.getByRole('button', { name: 'Draw', exact: true }).click(),
  ]);
  assert.equal(canvas.url(), desktop + '/canvas?from=vimmers');
  await canvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await canvas.locator('#error').isHidden());
  assert(await canvas.locator('#canvas-zoom').isHidden(), 'desktop Canvas has no mobile zoom controls');
  assert(await canvas.locator('#canvas-speed').isHidden(), 'desktop Canvas has no mobile speed button');
  assert(await canvas.locator('#canvas-map').isHidden(), 'desktop Canvas has no mobile Fullmap button');
  assert.equal(await canvas.evaluate(() => window.opener), null);
  const receivedBytes = page => page.evaluate(() => {
    if (window.receivedDrawing?.kind === 'vma') return Array.from(new Uint8Array(window.receivedDrawing.data));
  });
  const sampleBytes = await receivedBytes(canvas);
  assert(sampleBytes?.length, 'Draw hands the built-in Vimmy to Canvas as VMA');
  if (await canvas.locator('#sound-hint').isVisible()) {
    await canvas.keyboard.press('Enter');
    await canvas.locator('#sound-hint').waitFor({ state: 'hidden' });
  }
  const wasm = await canvas.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  await canvas.waitForFunction(w => !(w.canvas_key_scope() & 32), wasm);
  // Finish playback in the headless popup before exporting its ink.
  await canvas.bringToFront();
  for (let i = 0; i < 4; i++) {
    await canvas.keyboard.press('Shift', { delay: 75 });
    await canvas.waitForTimeout(100);
  }
  await canvas.waitForFunction(w => Boolean(w.canvas_key_scope() & 32), wasm, { timeout: 90000 });
  await canvas.keyboard.press('e');
  const exportSvg = canvas.locator('#drawing-preview svg');
  await exportSvg.waitFor();
  const fittedSize = svg => svg.evaluate(node => {
    const { width, height } = node.viewBox.baseVal;
    const { a, d } = node.getScreenCTM();
    return [width * a, height * d].map(Math.round);
  });
  const exportSize = await fittedSize(exportSvg);
  const [vimmyDraft] = await Promise.all([
    canvas.waitForEvent('popup'), canvas.getByRole('button', { name: 'Open in Vimmers (new tab)' }).click(),
  ]);
  const vimmyName = vimmyDraft.getByRole('textbox', { name: 'Name' });
  await vimmyName.waitFor();
  const vimmyArtwork = vimmyDraft.getByRole('img', { name: 'Preview of drawing draft' });
  assert.deepEqual(await fittedSize(vimmyArtwork), exportSize, 'Vimmy fills the same space in both previews');
  assert.equal(await vimmyDraft.evaluate(() => window.opener), null);
  await canvas.close();
  assert.equal(await vimmyDraft.getByRole('button', { name: 'Edit', exact: true }).count(), 0);
  assert(await vimmyName.evaluate(input => document.activeElement === input && !input.readOnly),
    'the name is ready for typing as soon as the draft opens');
  await vimmyDraft.keyboard.type('Minted Vimmy');
  assert.equal(await vimmyName.inputValue(), 'Minted Vimmy');
  assert(await vimmyDraft.locator('#draft-note').isHidden());
  await vimmyDraft.getByRole('button', { name: 'Continue', exact: true }).click();
  await vimmyDraft.getByRole('dialog', { name: 'Drawing draft' }).waitFor({ state: 'hidden' });
  await vimmyDraft.getByRole('listitem', { name: 'Minted Vimmy', exact: true }).click();
  const [mintedCanvas] = await Promise.all([
    vimmyDraft.waitForEvent('popup'), vimmyDraft.getByRole('button', { name: 'Draw', exact: true }).click(),
  ]);
  await mintedCanvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await mintedCanvas.locator('#error').isHidden());
  assert.deepEqual(await receivedBytes(mintedCanvas), sampleBytes, 'the same Vimmy starts Canvas playback with identical VMA');
  await mintedCanvas.close();
  // Keep the later gallery-count assertions independent of this round trip.
  await vimmyDraft.evaluate(() => new Promise((resolve, reject) => {
    const request = indexedDB.deleteDatabase('vimmers-mock-mints');
    request.onsuccess = resolve;
    request.onerror = () => reject(request.error);
  }));
  await vimmyDraft.close();
  await samples.close();

  const mobile = await openContext(devices['iPhone 13']);
  async function openMobileSample(name) {
    const mobileGallery = await mobile.newPage();
    await mobileGallery.goto(gallery);
    await mobileGallery.getByRole('button', { name: 'Find', exact: true }).tap();
    await mobileGallery.getByRole('textbox', { name: 'Find by name' }).fill(name);
    await mobileGallery.getByRole('listitem', { name, exact: true }).tap();
    const [viewer] = await Promise.all([
      mobileGallery.waitForEvent('popup'), mobileGallery.getByRole('button', { name: 'Draw', exact: true }).tap(),
    ]);
    assert.equal(viewer.url(), desktop + '/canvas?from=vimmers');
    return viewer;
  }
  const speedViewer = await openMobileSample('vimmy');
  await checkMobilePlaybackSpeed(speedViewer);
  const speedError = speedViewer.locator('#error');
  assert(await speedError.isHidden(), await speedError.textContent());
  await speedViewer.close();

  const viewer = await openMobileSample('a small diamond');
  await viewer.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  const mobileError = viewer.locator('#error');
  assert(await mobileError.isHidden(), await mobileError.textContent());
  assert((await receivedBytes(viewer))?.length);
  assert(await viewer.locator('#sound-hint').isHidden());
  const mobileWasm = await viewer.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  await viewer.waitForFunction(w => !(w.canvas_key_scope() & 32), mobileWasm);
  await viewer.waitForFunction(w => Boolean(w.canvas_key_scope() & 32), mobileWasm);
  await viewer.setViewportSize({ width: 844, height: 390 });
  const surface = viewer.locator('#vimmer');
  assert(await surface.evaluate(canvas => {
    canvas.focus();
    const { width, height } = canvas.getBoundingClientRect();
    return width > 0 && height > 0 && canvas.inert && document.activeElement !== canvas &&
      document.elementFromPoint(width / 2, height / 2) !== canvas;
  }));
  await viewer.touchscreen.tap(420, 190);
  await checkCanvasGestures(viewer);
  for (const key of ['Tab', 'j', 'e', 't', 'Escape']) await viewer.keyboard.press(key);
  assert.equal(viewer.url(), desktop + '/canvas?from=vimmers');
  assert(await viewer.locator('#drawing-export').isHidden());
  assert(await viewer.locator('#canvas-text').isHidden());
  assert(await surface.evaluate(canvas => document.activeElement !== canvas));
  await mobile.close();

  const sender = await context.newPage();
  await sender.goto(desktop + '/large-drawing-test');
  async function openFixtureDraft(button) {
    const [page] = await Promise.all([
      sender.waitForEvent('popup'), sender.getByRole('button', { name: button, exact: true }).click(),
    ]);
    const dialog = page.getByRole('dialog', { name: 'Drawing draft' });
    const name = dialog.getByRole('textbox', { name: 'Name' });
    await name.waitFor();
    return { page, dialog, name, mint: dialog.getByRole('button', { name: 'Continue', exact: true }) };
  }
  async function artGeometry(svg) {
    await svg.locator('path').first().waitFor({ state: 'attached' });
    const artwork = await svg.evaluate(node => {
      const { width, height } = node.viewBox.baseVal;
      const box = node.getBoundingClientRect();
      const { a, d } = node.getScreenCTM();
      return {
        occupied: [width * a / box.width, height * d / box.height],
        scale: [a, d],
        geometry: [node.getAttribute('viewBox'), node.innerHTML],
      };
    });
    assert(Math.abs(artwork.scale[0] - artwork.scale[1]) < 0.00001, 'the artwork is not stretched');
    assert(Math.abs(Math.max(...artwork.occupied) - 1) < 0.001, 'the whole drawing fits against its limiting edge');
    return artwork.geometry;
  }
  async function checkDrawingSize(pane, width, height) {
    const label = pane.getByRole('note', { name: `Drawing size: ${width} by ${height} Vimmer cells` });
    await label.waitFor();
    assert.equal(await label.textContent(), `${width} × ${height}`);
    const gaps = await label.evaluate(element => {
      const label = element.getBoundingClientRect();
      const preview = element.parentElement.getBoundingClientRect();
      return [preview.right - label.right, preview.bottom - label.bottom];
    });
    assert(gaps.every(gap => gap > 0 && gap < 16), 'size sits inside the bottom-right corner');
  }
  async function checkGalleryArtwork(page, handle, expected, width, height) {
    const card = page.getByRole('listitem', { name: handle, exact: true });
    const label = `Preview of ${handle}`;
    for (const filter of ['My', 'Find']) {
      await page.getByRole('button', { name: filter, exact: true }).click();
      if (filter === 'Find') await page.getByRole('textbox', { name: 'Find by name' }).fill(handle);
      assert.deepEqual(await artGeometry(card.getByRole('img', { name: label })), expected,
        `${handle} has the same ink and bounds in ${filter} as in the draft`);
      await checkDrawingSize(card, width, height);
    }
    await card.click();
    const detail = page.getByRole('dialog', { name: handle, exact: true });
    assert.deepEqual(await artGeometry(detail.getByRole('img', { name: label })), expected,
      `${handle} has the same ink and bounds in the detail view`);
    await checkDrawingSize(detail, width, height);
    const offer = detail.locator('#offer');
    assert(await offer.isHidden() && await offer.isDisabled(), 'locally minted drawings cannot receive offers');
    const stage = await detail.locator('.vimmers-stage').boundingBox();
    const draw = await detail.getByRole('button', { name: 'Draw', exact: true }).boundingBox();
    assert(Math.abs(draw.x - stage.x) < 1 && Math.abs(draw.width - stage.width) < 1,
      'Draw fills the preview width for a locally minted drawing');
    await page.keyboard.press('Escape');
    await detail.waitFor({ state: 'hidden' });
  }
  const { page: target, dialog: draft, name, mint } = await openFixtureDraft('Send large drawing');
  const draftArtwork = dialog => dialog.getByRole('img', { name: 'Preview of drawing draft' });
  const wideGeometry = await artGeometry(draftArtwork(draft));
  // 3,000 dots one cell apart cover 2,999¾ × ¾ cells including the pen radius.
  await checkDrawingSize(draft, 3000, 1);
  const viewport = target.viewportSize();
  await target.setViewportSize({ width: 390, height: 640 });
  await checkDrawingSize(draft, 3000, 1);
  await target.setViewportSize(viewport);
  assert.equal(target.url(), gallery + '/');
  assert.equal(await target.evaluate(() => window.opener), null);
  await sender.waitForFunction(() => Number(document.body.dataset.sent) === 9004);
  assert(await mint.isDisabled());
  const handle = 'Large drawing with a very long name to test the shelf';
  await name.click();
  await name.fill('   ');
  assert(await mint.isDisabled(), 'whitespace alone cannot advance the draft');
  await name.fill(`  ${handle}  `);
  await target.evaluate(() => {
    const add = IDBObjectStore.prototype.add;
    IDBObjectStore.prototype.add = function () {
      IDBObjectStore.prototype.add = add;
      throw new DOMException('Test save failure', 'QuotaExceededError');
    };
  });
  await mint.click();
  await draft.getByText('Could not save this drawing on this device. Try again.').waitFor();
  assert(await draft.isVisible(), 'a failed mint leaves the draft open');
  assert.equal(await name.inputValue(), `  ${handle}  `);
  await mint.click();
  await draft.waitFor({ state: 'hidden' });
  await target.getByRole('listitem', { name: handle, exact: true }).waitFor();
  await target.reload();
  const item = target.getByRole('listitem', { name: handle, exact: true });
  await item.getByRole('img', { name: `Preview of ${handle}` }).waitFor();
  assert.equal(await item.locator('.vimmers-info').innerText(), handle, 'saved cards have no extra label');
  assert.equal(await target.locator('#shelf-status').textContent(), '', 'the shelf has no local-save note');
  await item.locator('.vimmers-stage span').waitFor({ state: 'detached' });
  const my = target.getByRole('button', { name: 'My', exact: true });
  const find = target.getByRole('button', { name: 'Find', exact: true });
  const query = target.getByRole('textbox', { name: 'Find by name' });
  const sample = target.getByRole('listitem', { name: 'vimmy', exact: true });
  const size = async card => {
    const { width, height } = await card.boundingBox();
    return [width, height].map(Math.round);
  };
  for (const width of [1728, 800, 768, 767, 390]) {
    await target.setViewportSize({ width, height: 900 });
    await my.click();
    assert.equal(await target.locator('#drawings li:visible').count(), 1);
    const mySize = await size(item);
    const grid = await target.locator('#drawings').boundingBox();
    if (width < 768) assert(Math.abs(mySize[0] - grid.width) < 1, `a drawing fills the compact row at ${width}px`);
    else assert(mySize[0] < grid.width, `a lone mint doesn't fill the row at ${width}px`);
    await find.click();
    await query.fill(handle);
    assert.deepEqual(await size(item), mySize, `mint size doesn't change between My and Find at ${width}px`);
    await query.fill('vimmy');
    await sample.waitFor();
    assert.deepEqual(await size(sample), mySize, `the mint and studio cards match at ${width}px`);
  }
  await my.click();
  assert.equal(target.url(), gallery + '/');
  await target.setViewportSize({ width: 1280, height: 900 });
  await checkGalleryArtwork(target, handle, wideGeometry, 3000, 1);
  for (const [button, title, width, height] of [
    ['Send dense drawing', 'Dense drawing', 31, 26],
    ['Send diamond', 'Diamond drawing', 5, 5],
  ]) {
    const test = await openFixtureDraft(button);
    const artwork = draftArtwork(test.dialog);
    const geometry = await artGeometry(artwork);
    await checkDrawingSize(test.dialog, width, height);
    if (button === 'Send diamond') {
      const scaled = await openFixtureDraft('Send scaled diamond');
      await checkDrawingSize(scaled.dialog, 13, 13);
      assert.deepEqual(await fittedSize(draftArtwork(scaled.dialog)), await fittedSize(artwork),
        'the badge distinguishes diamonds that fit at the same displayed size');
      await scaled.name.click();
      assert(await scaled.name.isEditable());
      await scaled.page.mouse.click(2, 2);
      await scaled.dialog.waitFor({ state: 'hidden' });
      await scaled.page.close();
    }
    await test.name.click();
    await test.name.fill(title);
    await test.mint.click();
    await test.dialog.waitFor({ state: 'hidden' });
    await checkGalleryArtwork(test.page, title, geometry, width, height);
    if (button === 'Send diamond') {
      const sample = test.page.getByRole('listitem', { name: 'a small diamond', exact: true });
      const sampleArt = sample.getByRole('img', { name: 'Preview of a small diamond' });
      const mintedArt = test.page.getByRole('listitem', { name: title, exact: true })
        .getByRole('img', { name: `Preview of ${title}` });
      const mintedSize = await fittedSize(mintedArt);
      await test.page.getByRole('button', { name: 'Find', exact: true }).click();
      await test.page.getByRole('textbox', { name: 'Find by name' }).fill('a small diamond');
      assert.deepEqual(await artGeometry(sampleArt), geometry, 'the built-in sample uses the same ink as its mock mint');
      assert.deepEqual(await fittedSize(sampleArt), mintedSize, 'the sample and its mint fill the same space');
      await sample.click();
      const detail = test.page.getByRole('dialog', { name: 'a small diamond', exact: true });
      assert.deepEqual(await artGeometry(detail.getByRole('img', { name: 'Preview of a small diamond' })), geometry);
      await checkDrawingSize(detail, width, height);
    }
    await test.page.close();
  }
  console.log('VMA previews match across drafts, thumbnails, and details, including a sample and its mock mint.');
} finally {
  await browser.close();
}
