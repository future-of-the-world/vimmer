import assert from 'node:assert/strict';
import { chromium } from 'playwright';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const desktop = 'https://vimmer.dev';
const gallery = 'https://vimmers.dev';
const manifestResponse = await fetch(new URL('/asset-manifest.json', base));
assert(manifestResponse.ok);
const handoff = (await manifestResponse.json())['drawing-handoff.mjs'];
assert(handoff);
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const context = await browser.newContext();
  // Run on distinct production origins without hitting either public deployment.
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== desktop && url.origin !== gallery) return route.abort();
    if (url.pathname === '/large-drawing-test' && url.origin === desktop) {
      return route.fulfill({ contentType: 'text/html', body: `
        <button>Send large drawing</button>
        <script type="module">
          import { galleryPage, sendDrawing } from '${handoff}';
          // Canonical VMA with 3,000 dots. Each dot is a small positive X delta.
          const bytes = new Uint8Array(4 + 3000 * 3);
          bytes.set([86, 77, 65, 1]);
          for (let i = 7; i < bytes.length; i += 3) bytes[i] = 4;
          document.querySelector('button').onclick = () => {
            sendDrawing(galleryPage, () => ({ kind: 'vma', data: bytes.buffer }))
              .then(() => { document.body.dataset.sent = bytes.byteLength; });
          };
        </script>` });
    }
    const pathname = url.origin === gallery && url.pathname === '/' ? '/vimmers' : url.pathname;
    const response = await route.fetch({ url: new URL(pathname + url.search, base).href });
    await route.fulfill({ response });
  });

  const samples = await context.newPage();
  await samples.goto(gallery);
  await samples.getByRole('button', { name: 'All', exact: true }).click();
  await samples.getByRole('listitem', { name: 'vimmy', exact: true }).click();
  const [canvas] = await Promise.all([
    samples.waitForEvent('popup'), samples.getByRole('button', { name: 'Draw', exact: true }).click(),
  ]);
  assert.equal(canvas.url(), desktop + '/canvas?from=vimmers');
  await canvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await canvas.locator('#error').isHidden());
  assert.equal(await canvas.evaluate(() => window.opener), null);
  if (await canvas.locator('#sound-hint').isVisible()) {
    await canvas.keyboard.press('Enter');
    await canvas.locator('#sound-hint').waitFor({ state: 'hidden' });
  }
  const wasm = await canvas.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  await canvas.waitForFunction(w => !(w.canvas_key_scope() & 32), wasm);
  // Finish the exact sample from the gallery, including its charged half steps.
  for (let i = 0; i < 4; i++) {
    await canvas.keyboard.press('Shift', { delay: 75 });
    await canvas.waitForTimeout(100);
  }
  await canvas.waitForFunction(w => Boolean(w.canvas_key_scope() & 32), wasm, { timeout: 90000 });
  await canvas.keyboard.press('t');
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
  await vimmyDraft.getByRole('button', { name: 'Enter name', exact: true }).click();
  assert(await vimmyName.evaluate(input => document.activeElement === input));
  await vimmyDraft.keyboard.type('Keep this draft');
  assert.equal(await vimmyName.inputValue(), 'Keep this draft');
  assert(await vimmyDraft.locator('#draft-note').isHidden());
  assert(await vimmyDraft.getByRole('button', { name: 'Mock mint', exact: true }).isEnabled());
  await vimmyDraft.close();
  await samples.close();

  const sender = await context.newPage();
  await sender.goto(desktop + '/large-drawing-test');
  const [target] = await Promise.all([
    sender.waitForEvent('popup'), sender.getByRole('button', { name: 'Send large drawing' }).click(),
  ]);
  const draft = target.getByRole('dialog', { name: 'Drawing draft' });
  const mint = draft.getByRole('button', { name: 'Mock mint', exact: true });
  const name = draft.getByRole('textbox', { name: 'Name' });
  await name.waitFor();
  assert.equal(target.url(), gallery + '/');
  assert.equal(await target.evaluate(() => window.opener), null);
  await sender.waitForFunction(() => Number(document.body.dataset.sent) === 9004);
  assert(await mint.isDisabled());
  const handle = 'Large drawing with a very long name to test the shelf';
  await name.fill(`  ${handle}  `);
  await mint.click();
  await draft.getByText('Mock minted. Saved on this device; no transaction was sent.').waitFor();
  await target.reload();
  const item = target.getByRole('listitem', { name: handle, exact: true });
  await item.getByText('Mock minted').waitFor();
  await item.getByRole('img', { name: `Preview of ${handle}` }).waitFor();
  await item.locator('.vimmers-stage span').waitFor({ state: 'detached' });
  const my = target.getByRole('button', { name: 'My', exact: true });
  const all = target.getByRole('button', { name: 'All', exact: true });
  const sample = target.getByRole('listitem', { name: 'vimmy', exact: true });
  const size = async card => {
    const { width, height } = await card.boundingBox();
    return [width, height].map(Math.round);
  };
  for (const width of [1728, 800, 390]) {
    await target.setViewportSize({ width, height: 900 });
    await my.click();
    assert.equal(await target.locator('#drawings li:visible').count(), 1);
    const mySize = await size(item);
    const grid = await target.locator('#drawings').boundingBox();
    assert(mySize[0] < grid.width, `a lone mint doesn't fill the row at ${width}px`);
    await all.click();
    await sample.waitFor();
    assert.deepEqual(await size(item), mySize, `mint size doesn't change between My and All at ${width}px`);
    assert.deepEqual(await size(sample), mySize, `the mint and studio cards match at ${width}px`);
  }
  assert.equal(target.url(), gallery + '/');
  console.log('Cross-origin drafts survive Canvas closing; 9,004-byte VMA handoff, name entry, mock mint and reload verified.');
} finally {
  await browser.close();
}
