import assert from 'node:assert/strict';
import { chromium } from 'playwright';

const base = process.env.VIMMER_URL || 'http://127.0.0.1:8000';
const url = new URL('/canvas?from=gallery', base).href;
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const viewport = { width: 960, height: 640 };
  const page = await browser.newPage({ viewport });
  // Exercise the real key chords without changing the system clipboard.
  await page.addInitScript(() =>
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: async text => {
          window.copiedScript = text;
        },
      },
    }),
  );
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(url);
  const canvasUrl = page.url(); // Cloudflare Pages adds the trailing slash.
  await page.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await page.locator('#error').isHidden(), await page.locator('#error').textContent());
  const canvas = page.locator('#vimmer');
  const text = page.locator('#canvas-text');
  const input = page.getByRole('textbox', { name: 'Recording text' });
  const drawingExport = page.getByRole('dialog', { name: 'Your Drawing' });
  await page.evaluate(async () => {
    const { canvas_key_scope, canvas_fullmap_grid_top } = await import(
      document.querySelector('#vimmer').dataset.module
    );
    window.readCanvasKeyScope = canvas_key_scope;
    window.fullmapGridTop = () => {
      const { top, width, height } = document.querySelector('#vimmer').getBoundingClientRect();
      return top + canvas_fullmap_grid_top(width, height);
    };
  });
  const scope = (flag, active = true) =>
    page.waitForFunction(([flag, active]) => Boolean(window.readCanvasKeyScope() & flag) === active, [flag, active]);
  const ready = value => scope(64, value);
  const fullmap = value => scope(2, value);
  const belowRuler = () =>
    page.waitForFunction(() => {
      const top = document.querySelector('#canvas-text').getBoundingClientRect().top;
      return Math.abs(top - window.fullmapGridTop() - 4) < 0.1;
    });
  const textTop = () => text.evaluate(el => el.getBoundingClientRect().top);
  const copy = async chord => {
    await page.evaluate(() => {
      window.copiedScript = null;
    });
    await page.keyboard.press(chord, { delay: 80 });
    await page.waitForFunction(() => window.copiedScript !== null);
    return page.evaluate(() => window.copiedScript);
  };

  await canvas.focus();
  await ready(true);
  await page.keyboard.press('Shift+t');
  assert(await text.isHidden());
  await page.keyboard.press('t');
  await text.waitFor();
  await belowRuler();
  const normalTop = await textTop();
  assert(await input.evaluate(el => el === document.activeElement));
  assert.equal(await page.locator('dialog[open]').count(), 0, 'recording never opens a dialog');
  assert(
    await input.evaluate(el => {
      const { outlineStyle, outlineWidth, outlineColor } = getComputedStyle(el);
      return outlineStyle === 'solid' && parseFloat(outlineWidth) >= 2 && outlineColor === 'rgb(66, 73, 64)';
    }),
    'the recording field has a visible Vimmer focus ring',
  );
  assert.equal(
    await text.locator('#canvas-text-help').textContent(),
    'Enter / draw · Shift+Enter / new line · Esc / cancel',
  );
  await page.keyboard.type('text');
  await page.keyboard.press('Shift+Enter');
  await page.keyboard.type('test');
  assert.equal(await input.inputValue(), 'text\ntest');
  assert(await drawingExport.isHidden(), 'e is typed normally while entering text');
  await input.evaluate(el => {
    el.setSelectionRange(0, 4);
    const clipboardData = new DataTransfer();
    clipboardData.setData('text/plain', 'e\u0301👩🏽‍💻\r\n');
    el.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }));
  });
  assert.equal(await input.inputValue(), 'text\nteste\u0301👩🏽‍💻\n', 'paste appends even with text selected');
  await input.evaluate(el => el.setSelectionRange(0, 4));
  await page.keyboard.press('Delete');
  assert.equal(await input.inputValue(), 'text\nteste\u0301👩🏽‍💻');
  await page.keyboard.press('Backspace');
  assert.equal(await input.inputValue(), 'text\nteste\u0301', 'Backspace removes the whole emoji');
  await page.keyboard.press('Delete');
  assert.equal(await input.inputValue(), 'text\ntest', 'Delete removes the base letter and its accent together');
  await input.dispatchEvent('compositionstart');
  await page.keyboard.press('Enter');
  assert(await text.isVisible(), 'Enter must not submit during IME composition');
  await input.dispatchEvent('compositionend');
  await page.keyboard.press('Escape');
  await text.waitFor({ state: 'hidden' });
  assert.equal(page.url(), canvasUrl, 'Escape cancels rather than returning to Gallery');
  assert(await canvas.evaluate(el => el === document.activeElement));

  const masks = await page.evaluate(async () => {
    const manifest = await (await fetch('/asset-manifest.json')).json();
    const { textMask } = await import(manifest['canvas-text.mjs']);
    const { text_drawing_limits } = await import(document.querySelector('#vimmer').dataset.module);
    const limits = text_drawing_limits();
    const { width, height, alpha } = textMask('t\nt', limits);
    const occupied = (first, last) => alpha.slice(first * width, last * width).some(a => a > 116);
    let cjk;
    try {
      const a = textMask('中', limits).alpha;
      const b = textMask('文', limits).alpha;
      cjk = a.some(a => a > 116) && b.some(b => b > 116) && a.some((v, i) => v !== b[i]);
    } catch (error) {
      if (!/No available font could draw/.test(error.message)) throw error;
      cjk = null;
    }
    const widthOf = text => textMask(text, limits).width;
    return {
      width,
      height,
      top: occupied(0, 48),
      gap: occupied(48, 56),
      bottom: occupied(56, height),
      cjk,
      narrow: widthOf('ll'),
      wide: widthOf('WW'),
      spaced: widthOf('l l'),
      hello: widthOf('Hello'),
    };
  });
  assert.equal(masks.height, 104);
  assert(masks.top && !masks.gap && masks.bottom, 'multiline spacing is unchanged');
  assert(masks.width < 48 && masks.narrow < masks.wide / 2, 'narrow glyphs use their own advances');
  assert(masks.spaced > masks.narrow, 'explicit spaces are preserved');
  assert(masks.hello < 180, 'Hello no longer uses five full-width slots');
  assert.notEqual(masks.cjk, false, 'Chinese characters have distinct ink masks');
  if (process.env.VIMMER_REQUIRE_CJK === '1') assert(masks.cjk, 'Chinese glyphs require a fallback font');

  for (let i = 0; i < 3; i++) {
    await page.keyboard.press('=', { delay: 80 });
    await page.waitForTimeout(120);
  }
  await page.keyboard.press('=', { delay: 1400 });
  await fullmap(true);
  await page.keyboard.press('t');
  await text.waitFor();
  await belowRuler();
  assert.equal(await textTop(), normalTop, 'the recorder uses the same inset in both modes');
  await page.setViewportSize({ width: 960, height: 960 });
  await belowRuler();
  assert((await textTop()) > normalTop, 'the recorder follows the resize of the coordinate ruler');
  await page.setViewportSize(viewport);
  await belowRuler();
  await input.fill('Discard this');
  await page.keyboard.down('Escape');
  await text.waitFor({ state: 'hidden' });
  await page.keyboard.down('Escape'); // Repeat after focus has returned to the full map.
  await page.waitForTimeout(120);
  await page.keyboard.up('Escape');
  await fullmap(true);
  assert(await canvas.evaluate(el => el === document.activeElement), 'cancel returns focus to the full map');

  // Deliberately arm a live charge and pen lift: they must not alter generated text.
  await page.keyboard.press('s');
  await page.keyboard.press("'");
  await page.keyboard.press('t');
  await text.waitFor();
  assert.equal(await input.inputValue(), '');
  for (const blank of ['', ' \t\n\u00a0', '\u200b\u200d\ufe0f', '\u2800']) {
    await input.fill(blank);
    await page.keyboard.press('Enter');
    assert(await text.isVisible(), 'blank Enter keeps recording open');
    assert(await input.evaluate(el => el === document.activeElement));
    assert.equal(await input.inputValue(), blank);
    assert.equal(await text.locator('output').textContent(), '', 'blank Enter shows no message');
    assert(await page.evaluate(() => Boolean(window.readCanvasKeyScope() & 64)), 'blank Enter starts no drawing');
  }
  for (const [value, notice] of [
    ['\u{10ffff}', 'Cannot draw symbol U+10FFFF'],
    ['\u0001', 'Cannot draw symbol U+0001'],
    ['a'.repeat(16385), 'Text is too long'],
    ['a\n'.repeat(146), 'Text is too long'],
    ['W'.repeat(200), 'Text is too long'],
  ]) {
    await input.fill(value);
    await page.keyboard.press('Enter');
    assert.equal(await text.getByRole('alert').textContent(), notice);
    assert.equal(await input.inputValue(), value);
  }
  await input.fill('—\n—');
  await page.keyboard.press('Enter');
  await text.waitFor({ state: 'hidden' });
  await ready(false);
  await ready(true);
  await fullmap(true);
  const script = await copy('Control+c');
  assert.equal(await copy('Meta+c'), script, 'both copy shortcuts return the generated script');
  await page.keyboard.press('e');
  const preview = drawingExport.getByRole('img', { name: 'Preview of the entire drawing' });
  await preview.waitFor();
  assert(
    await preview.evaluate(svg => {
      const { width, height } = svg.viewBox.baseVal;
      return width > 10 && width <= 25 && height > 26 && height <= 52;
    }),
    'export contains both lines of the generated text at the default glyph size',
  );
  assert(
    await preview.evaluate(async (svg, source) => {
      const manifest = await (await fetch('/asset-manifest.json')).json();
      const { compileVmsToVma, renderVmaPreview } = await import(manifest['vimmer-preview-renderer.mjs']);
      const copy = document.createElementNS(svg.namespaceURI, 'svg');
      const ink = await renderVmaPreview(copy, await compileVmsToVma(source));
      const drawn = svg.viewBox.baseVal;
      return Math.abs(ink.width - drawn.width) < 0.01 && Math.abs(ink.height - drawn.height) < 0.01;
    }, script),
    'the copied Vimmerscript contains both lines of the completed drawing',
  );
  await page.keyboard.press('Escape');
  await drawingExport.waitFor({ state: 'hidden' });
  await fullmap(true);
  await page.keyboard.press('Escape');
  await fullmap(false);
  assert.equal(page.url(), canvasUrl, 'Escape closes the full map rather than leaving Canvas');
  await page.keyboard.press('l', { delay: 80 });
  await ready(true);
  assert.equal(await copy('Control+c'), 'l', 'a new manual move replaces the copied text drawing');
  // Keep ordinary playback active long enough that only Enter can finish
  // within the deadline, even at the fastest preset.
  assert(
    await canvas.evaluate(async el => {
      const { queue_paste } = await import(el.dataset.module);
      return queue_paste('ljhk'.repeat(512));
    }),
  );
  await ready(false);
  for (let i = 0; i < 4; i++) await page.keyboard.press('Shift', { delay: 60 });
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => Boolean(window.readCanvasKeyScope() & 64), undefined, { timeout: 5000 });

  assert.deepEqual(errors, []);
  console.log(
    `Canvas text placement, recording, full-script copy, export, and Enter to finish verified${masks.cjk ? ' (including Chinese glyphs)' : ''}`,
  );
} finally {
  await browser.close();
}
