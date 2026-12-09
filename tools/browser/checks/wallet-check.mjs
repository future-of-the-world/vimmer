import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { chromium, devices } from 'playwright';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const publicVimmers = 'https://vimmers.dev/';
const vimmers = new URL(process.env.VIMMERS_URL || '/vimmers', base);
const onVimmers = url => url.origin === vimmers.origin && url.pathname.replace(/\/$/, '') === vimmers.pathname.replace(/\/$/, '');
const address = '0QBj...lLoi';
const browser = await chromium.launch({ channel: 'chrome', headless: true });

async function fixture(page, target = page) {
  const module = await page.locator('body').getAttribute('data-ton-module');
  await target.route(new URL(module, page.url()).href, route => route.fulfill({
    contentType: 'text/javascript',
    body: `
      export const network = 'testnet';
      export const reader = { network, address: 'vimmers-contract', async page() {
        return { items: [
          { id: '1', handle: 'Wallet item', ownerKey: 'example', source: 'a(kl)a(jl)a(hj)a(hk)' },
          { id: '2', handle: 'Another item', ownerKey: 'other', bytes: new Uint8Array([86,77,65,1,0,0,5]) },
        ], done: true, pending: 0 };
      } };
      const sessionKey = 'ton-connect-storage_bridge-connection';
      const identity = { key: 'example', address: '0QBj01234567890lLoi', network };
      export const hasWalletSession = () => !!localStorage.getItem(sessionKey);
      export async function createWallet(account, fail) {
        window.walletInitialized = true;
        account(localStorage.getItem(sessionKey) === 'valid' ? identity : null);
        return {
          async open() {
            window.walletOpened = true;
            await window.walletOpenGate;
            if (window.walletError) fail({ name: window.walletError });
            else {
              localStorage.setItem(sessionKey, 'valid');
              account(identity);
            }
          },
          disconnect() {
            localStorage.removeItem(sessionKey);
            account(null);
          },
        };
      }
    `,
  }));
}

async function expectFilterWidths(filters, count) {
  const { width, widths } = await filters.evaluate(row => ({
    width: row.getBoundingClientRect().width,
    widths: [...row.querySelectorAll('button:not([hidden])')].map(button => button.getBoundingClientRect().width),
  }));
  assert.equal(widths.length, count);
  assert(widths.every(buttonWidth => Math.abs(buttonWidth - width / count) < 1),
    `${count} filters share the full compact row equally`);
}

async function expectSingleDrawingColumn(page) {
  const cards = page.locator('#drawings > li:visible');
  await cards.nth(2).waitFor();
  const { grid, boxes } = await cards.evaluateAll(items => ({
    grid: items[0].parentElement.getBoundingClientRect().toJSON(),
    boxes: items.map(item => item.getBoundingClientRect().toJSON()),
  }));
  assert.equal(boxes.length, 3);
  assert(boxes.every((box, i) => Math.abs(box.left - grid.left) < 1 &&
    Math.abs(box.width - grid.width) < 1 && (i === 0 || box.top >= boxes[i - 1].bottom)),
  'each drawing fills its own compact row');
}

async function expectFullWidthDetailActions(card) {
  const stage = await card.locator('.vimmers-stage').boundingBox();
  const draw = await card.getByRole('button', { name: 'Draw', exact: true }).boundingBox();
  const offer = await card.getByRole('button', { name: 'Offer', exact: true }).boundingBox();
  assert(draw.y >= stage.y + stage.height && draw.y === offer.y, 'actions sit below the preview');
  assert(Math.abs(draw.width - offer.width) < 1 && offer.x > draw.x + draw.width,
    'actions have equal widths with a gap');
  assert(Math.abs(draw.x - stage.x) < 1 && Math.abs(offer.x + offer.width - stage.x - stage.width) < 1,
    'actions fill the preview width with matching side padding');
}

try {
  const desktopContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const desktop = await desktopContext.newPage();
  desktop.setDefaultTimeout(10000);
  await desktop.goto(base.href);
  assert.equal(await desktop.locator('h1').textContent(), 'Vimmer', 'a narrow desktop stays on Home');
  await desktop.setViewportSize({ width: 1728, height: 900 });
  await desktop.goto(vimmers.href);
  assert.equal(await desktop.locator('body').getAttribute('data-mode'), 'mock', 'build with VIMMER_TON_MOCK=1');
  const home = 'https://vimmer.dev/';
  await desktop.route(home, route => route.fulfill({ contentType: 'text/html', body: '<title>Home</title>' }));
  const homeLink = desktop.getByRole('link', { name: 'Vimmer', exact: true });
  assert.equal(await homeLink.getAttribute('href'), home);
  assert.equal(await desktop.locator('#vimmers-name').textContent(), 'Vimmers');
  await desktop.keyboard.press('Tab');
  assert(await homeLink.evaluate(link => document.activeElement === link));
  await desktop.keyboard.press('Enter');
  await desktop.waitForURL(home);
  await desktop.goto(vimmers.href);
  await homeLink.click();
  await desktop.waitForURL(home);
  await desktop.goto(vimmers.href);
  await fixture(desktop);
  await desktop.reload();
  const all = desktop.getByRole('button', { name: 'All', exact: true });
  async function expectMyDefault() {
    await desktop.getByText('Studio samples aren’t owned by wallets.', { exact: true }).waitFor();
    assert.equal(await desktop.locator('#my-items').getAttribute('aria-pressed'), 'true');
    assert.equal(await desktop.locator('#drawings li:visible').count(), 0);
  }
  await expectMyDefault();
  await desktop.keyboard.press('l');
  assert.equal(await desktop.locator(':focus').getAttribute('id'), 'my-items');
  await desktop.keyboard.press('j');
  assert.equal(await all.getAttribute('aria-pressed'), 'true');
  assert.equal(await desktop.locator('#drawings li:visible').count(), 3);
  async function move(key, expected) {
    await desktop.keyboard.press(key);
    const focused = desktop.locator(':focus');
    assert.equal(await focused.getAttribute('aria-label') ?? await focused.innerText(), expected, key + ' moves keyboard focus');
  }
  const find = desktop.getByRole('button', { name: 'Find', exact: true });
  const query = desktop.getByRole('textbox', { name: 'Find by name' });
  await desktop.keyboard.press('j');
  assert.equal(await find.getAttribute('aria-pressed'), 'true');
  await desktop.keyboard.press('l');
  await move('Escape', 'Find'); // Empty query: return to the rail without leaving Find.
  await move('l', 'Find by name');
  await query.fill('ViM');
  await move('Enter', 'vimmy');
  assert(await desktop.locator('#drawing-detail').isHidden(), 'Enter selects without opening');
  await move('k', 'Find by name');
  assert.equal(await query.inputValue(), 'ViM', 'moving up to Find preserves the query');
  await move('Escape', 'vimmy');
  assert.equal(await query.inputValue(), 'ViM', 'Escape leaves the matches and query intact');
  await desktop.keyboard.press('Enter');
  await desktop.locator('#drawing-detail[open]').waitFor();
  await desktop.keyboard.press('Escape');
  await desktop.keyboard.press('/');
  await query.fill('no matching name');
  await desktop.keyboard.press('Enter');
  assert(await query.evaluate(input => input === document.activeElement));
  await move('Escape', 'Find');
  assert.equal(await find.getAttribute('aria-pressed'), 'true');
  assert.equal(await query.inputValue(), 'no matching name');
  await move('l', 'Find by name');
  await query.fill('two');
  const match = desktop.getByRole('listitem', { name: 'two rooms', exact: true });
  await match.hover();
  assert(await match.evaluate(card => card === document.activeElement), 'moving from the field focuses the result');
  await move('Escape', 'Find');
  assert.equal(await query.inputValue(), 'two', 'Escape from a result keeps the search intact');
  await move('Escape', 'All');
  await move('l', 'vimmy');
  await move('l', 'a small diamond');
  await move('l', 'two rooms');
  await move('l', 'two rooms');
  await move('h', 'a small diamond');
  await desktop.setViewportSize({ width: 640, height: 800 });
  await find.waitFor({ state: 'hidden' }); // The media-query change updates the desktop rail asynchronously.
  assert.equal(await desktop.locator('html').getAttribute('data-phone'), null);
  await find.waitFor({ state: 'hidden' });
  await expectFilterWidths(desktop.getByRole('group', { name: 'Filter drawings' }), 2);
  await expectSingleDrawingColumn(desktop);
  await move('l', 'a small diamond');
  await move('j', 'two rooms');
  await move('k', 'a small diamond');
  await move('k', 'vimmy');
  await move('k', 'vimmy');
  await move('j', 'a small diamond');
  await move('h', 'All');
  assert.equal(await all.getAttribute('aria-pressed'), 'true');
  await desktop.setViewportSize({ width: 1728, height: 900 });
  await desktop.keyboard.press('k');
  await expectMyDefault();
  await desktop.reload();
  await expectMyDefault();
  await all.click();
  const connect = desktop.getByRole('button', { name: 'Connect', exact: true });
  const reset = desktop.getByRole('button', { name: 'Reset wallet connection', exact: true });
  const note = desktop.locator('#wallet-note');
  assert.equal(await note.textContent(), '');
  const samples = desktop.locator('#drawings li');
  await samples.nth(2).waitFor();
  assert.equal(await samples.count(), 3);
  await samples.locator('.vimmers-stage span').first().waitFor({ state: 'detached' });
  assert.deepEqual(await samples.getByRole('heading').allInnerTexts(), ['vimmy', 'a small diamond', 'two rooms']);
  assert.deepEqual(await samples.getByRole('note', { name: /^Drawing size:/ }).allInnerTexts(),
    ['143 × 143', '5 × 5', '9 × 2'], 'sample thumbnails show their ink dimensions');
  const detail = desktop.locator('#drawing-detail');
  async function expectDetail(name) {
    await detail.getByRole('heading', { name, exact: true }).waitFor();
    await detail.locator('.vimmers-stage span').waitFor({ state: 'detached' });
    assert(await detail.getByRole('img', { name: `Preview of ${name}` }).isVisible());
  }
  await samples.nth(1).hover();
  await desktop.keyboard.press('Enter');
  await expectDetail('a small diamond');
  assert.equal(await detail.getByRole('button').count(), 2, 'the detail has no Back button');
  assert(await detail.evaluate(dialog => document.activeElement === dialog), 'open without focusing an action');
  assert.equal(await detail.evaluate(dialog => getComputedStyle(dialog).outlineStyle), 'none');
  const nameBox = await detail.getByRole('heading').boundingBox();
  const stageBox = await detail.locator('.vimmers-stage').boundingBox();
  assert(nameBox.y + nameBox.height <= stageBox.y, 'name sits above the preview');
  const draw = detail.getByRole('button', { name: 'Draw', exact: true });
  assert.equal(await draw.locator('.selection-arrow').textContent(), '→');
  const offer = detail.getByRole('button', { name: 'Offer' });
  assert(await offer.isDisabled());
  await expectFullWidthDetailActions(detail);
  await draw.hover();
  assert(await draw.evaluate(button => button === document.activeElement));
  await offer.hover();
  assert(await draw.evaluate(button => button === document.activeElement), 'disabled actions do not take focus on hover');
  await desktop.keyboard.press('l');
  assert(await draw.evaluate(button => button === document.activeElement), 'keyboard navigation skips the disabled action');
  assert(stageBox.width > (await samples.nth(1).locator('.vimmers-stage').boundingBox()).width);
  const [canvasPage] = await Promise.all([desktop.waitForEvent('popup'), desktop.keyboard.press('Enter')]);
  await canvasPage.setViewportSize(desktop.viewportSize());
  await canvasPage.waitForURL(url => url.pathname === '/canvas' && url.searchParams.get('from') === 'vimmers');
  assert.equal(new URL(canvasPage.url()).search + new URL(canvasPage.url()).hash, '?from=vimmers');
  await canvasPage.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await canvasPage.locator('#error').isHidden());
  const drawingUrl = canvasPage.url();
  const soundHint = canvasPage.locator('#sound-hint');
  if (await soundHint.isVisible()) {
    await canvasPage.keyboard.press('Enter');
    await soundHint.waitFor({ state: 'hidden' });
  }
  const wasm = await canvasPage.evaluateHandle(() => import(document.querySelector('#vimmer').dataset.module));
  const waitForFullmap = active => canvasPage.waitForFunction(
    ([wasm, active]) => Boolean(wasm.canvas_key_scope() & 2) === active, [wasm, active]);
  for (let i = 0; i < 3; i++) {
    await canvasPage.keyboard.press('=', { delay: 80 });
    await canvasPage.waitForTimeout(120);
  }
  await canvasPage.keyboard.press('=', { delay: 1400 });
  await waitForFullmap(true);
  await canvasPage.keyboard.press('Shift+t');
  const exportCard = canvasPage.getByRole('dialog', { name: 'Your Drawing', exact: true });
  assert(await exportCard.isHidden(), 'Modified export shortcut stays unclaimed');
  await canvasPage.keyboard.press('t');
  const downloadDrawing = exportCard.getByRole('link', { name: 'SVG', exact: true });
  assert.equal(await exportCard.getByRole('heading').count(), 0);
  assert.equal(await exportCard.getByRole('button', { name: 'Back', exact: true }).count(), 0);
  await downloadDrawing.waitFor();
  const preview = exportCard.locator('#drawing-preview');
  await preview.getByRole('img', { name: 'Preview of the entire drawing' }).waitFor();
  const canvasSize = preview.getByRole('note', { name: /^Drawing size:/ });
  const canvasSizeText = await canvasSize.textContent();
  assert.match(canvasSizeText, /^\d+ × \d+$/);
  const gaps = await canvasSize.evaluate(label => {
    const box = label.getBoundingClientRect(), preview = label.parentElement.getBoundingClientRect();
    return [preview.right - box.right, preview.bottom - box.bottom];
  });
  assert(gaps.every(gap => gap > 0 && gap < 16), 'size sits inside the bottom-right corner');
  assert(await preview.locator('svg path').evaluate(path => path.getTotalLength() > 0));
  const [svgDownload] = await Promise.all([canvasPage.waitForEvent('download'), downloadDrawing.click()]);
  assert.equal(svgDownload.suggestedFilename(), 'drawing.svg');
  assert.match(await readFile(await svgDownload.path(), 'utf8'), /<svg [^>]+viewBox="[^"]+"[\s\S]+<path [^>]+d="M/);
  async function moveCanvas(key, expected) {
    await canvasPage.keyboard.press(key);
    const focused = canvasPage.locator(':focus');
    assert.equal(await focused.getAttribute('aria-label') ?? await focused.innerText(), expected);
  }
  const formats = exportCard.locator('#drawing-formats');
  assert.deepEqual(await formats.locator('a, button').allTextContents(), ['SVG', 'PNG']);
  async function expectHighlight(label) {
    const highlighted = await exportCard.locator('a:visible, button:visible').evaluateAll(controls => controls
      .filter(control => getComputedStyle(control).backgroundColor !== 'rgba(0, 0, 0, 0)')
      .map(control => control.textContent));
    assert.deepEqual(highlighted, [label], 'only the focused control is highlighted');
  }
  async function exportPng() {
    const [download] = await Promise.all([canvasPage.waitForEvent('download'), canvasPage.keyboard.press('Enter')]);
    assert.equal(download.suggestedFilename(), 'drawing.png');
    const bytes = await readFile(await download.path());
    assert.equal(bytes.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
    const raster = await canvasPage.evaluate(async base64 => {
      const image = new Image();
      image.src = `data:image/png;base64,${base64}`;
      await image.decode();
      const canvas = document.createElement('canvas');
      const width = canvas.width = image.naturalWidth;
      const height = canvas.height = image.naturalHeight;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(image, 0, 0);
      const corner = [...ctx.getImageData(0, 0, 1, 1).data];
      const row = ctx.getImageData(0, height / 2, width, 1).data;
      return { width, height, corner, hasInk: row.some((value, i) => i % 4 === 3 && value >= 250 && row[i - 1] < 128) };
    }, bytes.toString('base64'));
    assert.equal(Math.max(raster.width, raster.height), 2048);
    assert.deepEqual(raster.corner, [0, 0, 0, 0]);
    assert(raster.hasInk, 'PNG preserves the drawing');
  }
  await expectHighlight('SVG');
  const png = exportCard.getByRole('button', { name: 'PNG' });
  await png.hover();
  await expectHighlight('PNG');
  for (const [pointerType, buttons] of [['touch', 0], ['pen', 0], ['mouse', 1]]) {
    await downloadDrawing.dispatchEvent('pointermove', { pointerType, buttons, clientX: 3, clientY: 3 });
    await expectHighlight('PNG');
  }
  await moveCanvas('h', 'SVG');
  await expectHighlight('SVG');
  await moveCanvas('l', 'PNG');
  await expectHighlight('PNG');
  await exportPng();
  await moveCanvas('h', 'SVG');
  await moveCanvas('l', 'PNG');
  await moveCanvas('l', 'Open in Vimmers (new tab)');
  const draftAction = exportCard.getByRole('button', { name: 'Open in Vimmers (new tab)', exact: true });
  assert.equal(await draftAction.textContent(), 'Open in Vimmers→');
  const exportSvg = await preview.locator('svg').evaluate(svg => svg.outerHTML);
  const artSize = svg => svg.evaluate(node => {
    const { width, height } = node.viewBox.baseVal;
    const { a, d } = node.getScreenCTM();
    const stroke = Number(node.querySelector('[stroke-width]').getAttribute('stroke-width'));
    return [width * a, height * d, stroke * a].map(value => Math.round(value * 10) / 10);
  });
  const canvasArtSize = await artSize(preview.locator('svg'));
  const dialogStyle = dialog => dialog.evaluate(element => {
    const { width, padding, backgroundColor, borderColor, fontSize } = getComputedStyle(element);
    const previewHeight = getComputedStyle(element.querySelector('.drawing-dialog-preview')).height;
    return { width, padding, backgroundColor, borderColor, fontSize, previewHeight };
  });
  const controlStyle = control => control.evaluate(element => {
    const { fontSize, paddingBlockStart, paddingInlineStart } = getComputedStyle(element);
    return { fontSize, paddingBlockStart, paddingInlineStart };
  });
  const compactControl = { fontSize: '16px', paddingBlockStart: '5.6px', paddingInlineStart: '9.6px' };
  for (const control of [...await formats.locator('a, button').all(), draftAction]) {
    assert.deepEqual(await controlStyle(control), compactControl);
  }
  const canvasDialogStyle = await dialogStyle(exportCard);
  assert.equal(canvasDialogStyle.width, '640px');
  assert.equal(canvasDialogStyle.padding, '20px');
  assert.equal(canvasDialogStyle.fontSize, '20px');
  assert.equal(canvasDialogStyle.previewHeight, '400px');
  const [draftPage] = await Promise.all([canvasPage.waitForEvent('popup'), canvasPage.keyboard.press('Enter')]);
  await draftPage.setViewportSize(canvasPage.viewportSize());
  const draft = draftPage.getByRole('dialog', { name: 'Drawing draft' });
  const nameEntry = draft.getByRole('textbox', { name: 'Name' });
  const continueDraft = draft.getByRole('button', { name: 'Continue', exact: true });
  const focusIs = control => control.evaluate(element => document.activeElement === element);
  await nameEntry.waitFor();
  assert.equal(await draft.getByRole('button', { name: 'Enter name', exact: true }).count(), 0);
  assert.equal(await nameEntry.getAttribute('placeholder'), 'Name');
  assert.deepEqual(await dialogStyle(draft), canvasDialogStyle, 'the draft and Canvas export share the same card style');
  assert.equal(await draft.getByRole('heading').count(), 0);
  assert.equal(await draft.getByRole('button', { name: 'Back', exact: true }).count(), 0);
  assert.equal(await draft.getByRole('note', { name: /^Drawing size:/ }).textContent(), canvasSizeText);
  assert.deepEqual(await controlStyle(continueDraft), compactControl);
  assert.equal(await nameEntry.evaluate(input => getComputedStyle(input).fontSize), canvasDialogStyle.fontSize);
  async function checkDraftStack() {
    const preview = await draft.locator('.drawing-dialog-preview').boundingBox();
    const name = await nameEntry.boundingBox();
    const button = await continueDraft.boundingBox();
    for (const control of [name, button]) {
      assert.equal(control.x, preview.x, 'draft controls align with the preview');
      assert.equal(control.width, preview.width, 'draft controls span the preview width');
    }
    assert.equal(button.height, name.height, 'both draft controls have the same height');
    assert(name.y > preview.y + preview.height, 'the name is below the preview');
    assert(button.y > name.y + name.height, 'Continue is below the name');
  }
  await checkDraftStack();
  const draftViewport = draftPage.viewportSize();
  await draftPage.setViewportSize({ width: 390, height: 600 });
  const compact = await dialogStyle(draft);
  assert(parseFloat(compact.width) <= 358, 'the compact card leaves room at both sides');
  assert.equal(compact.fontSize, '16px');
  assert(await draft.evaluate(element => element.scrollWidth <= element.clientWidth), 'compact draft fits without horizontal scrolling');
  await checkDraftStack();
  await draftPage.setViewportSize(draftViewport);
  assert.equal(await draft.getByRole('button', { name: 'Edit', exact: true }).count(), 0);
  const nameSelected = async () => await focusIs(nameEntry) && !await nameEntry.isEditable();
  const editingName = async () => await focusIs(nameEntry) && await nameEntry.isEditable();
  assert(await editingName(), 'the name field starts focused and editable');
  await draftPage.keyboard.press('i');
  assert.equal(await nameEntry.inputValue(), 'i', 'typing a name needs no activation shortcut');
  await draftPage.keyboard.press('Backspace');
  await draftPage.keyboard.press('Escape');
  assert(await nameSelected(), 'Escape leaves the empty name field selected but not editing');
  await draftPage.keyboard.press('Shift+i');
  assert(await nameSelected(), 'modified i is not a name shortcut');
  await draftPage.keyboard.down('i');
  assert(await editingName(), 'i enters name editing');
  await draftPage.keyboard.down('i');
  assert.equal(await nameEntry.inputValue(), '', 'the shortcut and its key repeats do not enter text');
  await draftPage.keyboard.up('i');
  await draftPage.keyboard.press('i');
  assert.equal(await nameEntry.inputValue(), 'i', 'i types normally in the name field');
  await draftPage.keyboard.press('Backspace');
  await draftPage.keyboard.down('Escape');
  await draftPage.keyboard.down('Escape');
  await draftPage.keyboard.up('Escape');
  assert(await nameSelected(), 'holding Escape ends editing without dismissing the draft');
  await draftPage.keyboard.down('Enter');
  assert(await editingName(), 'Enter edits the selected name field');
  await draftPage.keyboard.down('Enter');
  await draftPage.keyboard.up('Enter');
  assert(await editingName(), 'holding Enter does not toggle editing again');
  await draftPage.keyboard.type('my hjkl diamond');
  await continueDraft.hover();
  assert(await editingName(), 'pointer hover does not steal focus while typing');
  await draftPage.keyboard.down('Escape');
  assert(await focusIs(continueDraft), 'Escape moves focus from a filled name to Continue');
  await draftPage.keyboard.down('Escape');
  await draftPage.keyboard.up('Escape');
  assert(await draft.isVisible(), 'holding Escape after focus moves does not dismiss the draft');
  assert.equal(await nameEntry.inputValue(), 'my hjkl diamond');
  await nameEntry.click();
  await nameEntry.fill('   ');
  await draftPage.keyboard.press('Enter');
  assert(await nameSelected(), 'a whitespace-only name keeps focus when editing ends');
  assert(await continueDraft.isDisabled());
  await nameEntry.click();
  await nameEntry.fill('my diamond');
  await draftPage.keyboard.down('Enter');
  assert(await focusIs(continueDraft), 'Enter moves focus from a filled name to Continue');
  await draftPage.keyboard.down('Enter');
  await draftPage.keyboard.up('Enter');
  assert(await draft.isVisible(), 'moving focus, even with Enter held, does not submit');
  await nameEntry.click();
  assert(await editingName(), 'clicking the field starts editing');
  const draftPreview = draft.getByRole('img', { name: 'Preview of drawing draft' });
  assert(await draftPreview.isVisible());
  assert.deepEqual(await artSize(draftPreview), canvasArtSize, 'draft matches the Canvas ink bounds and pen width');
  assert.equal(await nameEntry.inputValue(), 'my diamond');
  assert(await draft.locator('#draft-note').isHidden(), 'there is no idle draft note');
  await draftPreview.click();
  assert(await focusIs(continueDraft), 'clicking the preview moves focus from a filled name to Continue');
  assert(await draft.isVisible(), 'clicking the preview does not submit');
  await draftPage.keyboard.press('k');
  assert(await nameSelected(), 'k moves up from Continue to the name');
  await draftPage.keyboard.press('j');
  assert(await focusIs(continueDraft), 'j moves down from the name to Continue');
  await draftPage.keyboard.press('h');
  assert(await nameSelected(), 'h still moves to the name');
  await draftPage.keyboard.press('l');
  assert(await focusIs(continueDraft), 'l still moves to Continue');
  assert(await draftPage.evaluate(() => !window.opener && !location.hash && !window.walletOpened));
  assert.equal(canvasPage.url(), drawingUrl, 'Opening a draft does not navigate away from Canvas');
  await draftPage.keyboard.press('Escape');
  await draft.waitFor({ state: 'hidden' });
  await draftPage.close();
  await canvasPage.bringToFront();
  assert(await exportCard.isVisible(), 'the independent draft does not dismiss the Canvas export');
  await canvasPage.keyboard.press('Escape');
  await exportCard.waitFor({ state: 'hidden' });
  await waitForFullmap(true);
  assert.equal(canvasPage.url(), drawingUrl, 'closing the export card stays in fullmap');
  assert(await canvasPage.locator('#vimmer').evaluate(canvas => document.activeElement === canvas));
  await canvasPage.keyboard.press('t');
  await downloadDrawing.waitFor();
  await preview.waitFor();
  assert.equal(await preview.locator('svg').evaluate(svg => svg.outerHTML), exportSvg, 'the Canvas drawing is unchanged by opening a draft');
  const bounds = await preview.boundingBox();
  await canvasPage.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
  await canvasPage.mouse.down();
  await canvasPage.mouse.move(2, 2);
  await canvasPage.mouse.up();
  assert(await exportCard.isVisible(), 'dragging from the preview to the backdrop keeps the card open');
  await canvasPage.mouse.click(2, 2);
  await exportCard.waitFor({ state: 'hidden' });
  await waitForFullmap(true);
  await canvasPage.keyboard.press('Escape', { delay: 120 });
  await waitForFullmap(false);
  assert.equal(canvasPage.url(), drawingUrl, 'The first Escape closes fullmap without leaving Canvas');
  await Promise.all([canvasPage.waitForEvent('close'), canvasPage.keyboard.down('Escape').catch(error => {
    if (!canvasPage.isClosed()) throw error;
  })]);
  await desktop.locator('#drawings li[aria-label="a small diamond"]:focus').waitFor();
  await move('l', 'two rooms');
  await desktop.keyboard.press('Enter');
  await expectDetail('two rooms');
  await detail.locator('.vimmers-stage').click();
  assert(await detail.isVisible(), 'clicking the preview keeps the card open');
  await desktop.mouse.click(2, 2);
  await detail.waitFor({ state: 'hidden' });
  assert.equal(await desktop.locator(':focus').getAttribute('aria-label'), 'two rooms');
  await samples.first().click();
  await expectDetail('vimmy');
  await desktop.keyboard.press('Escape');
  const before = await desktop.locator('#wallet-button').boundingBox();
  const rail = await desktop.locator('.vimmers-filters').boundingBox();
  const desktopGrid = await desktop.locator('.vimmers-grid').boundingBox();
  const header = await desktop.locator('.vimmers-header').boundingBox();
  assert(header.x > 0 && header.x <= 48 && 1728 - header.x - header.width <= 48,
    'wide desktop uses the window width with side padding');
  assert(rail.x + rail.width <= desktopGrid.x, 'desktop filters sit left of the grid');
  assert.deepEqual(await desktop.locator('.vimmers-filters button').allTextContents(), ['My', 'All', 'Find']);
  assert.equal(await desktop.locator('#all-items').getAttribute('aria-pressed'), 'true');
  const firstSample = await samples.first().boundingBox();
  const lastSample = await samples.last().boundingBox();
  assert.equal(firstSample.y, lastSample.y, 'the samples share a row at desktop width');
  assert(Math.abs(lastSample.x + lastSample.width - desktopGrid.x - desktopGrid.width) < 1,
    'the desktop sample row fills the gallery');
  await desktop.evaluate(() => {
    window.walletError = 'UnknownError';
    window.walletOpenGate = new Promise(resolve => { window.finishWalletOpen = resolve; });
  });
  await connect.click();
  await desktop.waitForFunction(() => window.walletOpened);
  const opening = desktop.getByRole('button', { name: 'Opening…', exact: true });
  assert(await opening.isDisabled());
  assert.equal(await opening.getAttribute('aria-busy'), 'true');
  assert.equal(await note.textContent(), '');
  assert.deepEqual(await opening.boundingBox(), before);
  assert.deepEqual(await desktop.locator('.vimmers-grid').boundingBox(), desktopGrid);
  await desktop.evaluate(() => { window.finishWalletOpen(); delete window.walletOpenGate; });
  await desktop.locator('#wallet-button:enabled').waitFor();
  assert(await connect.isVisible());
  assert.match(await note.textContent(), /^Could not update the wallet connection/);
  for (const [name, text] of [
    ['WalletWrongNetworkError', /^Wrong network\. Select a Testnet account/],
    ['UserRejectsError', /^Connection canceled/],
    ['WalletTransportError', /^Could not communicate with the wallet/],
    ['ManifestNotFoundError', /^The wallet could not read Vimmer/],
    ['UnknownError', /^Could not update the wallet connection/],
  ]) {
    await desktop.evaluate(name => { window.walletError = name; }, name);
    await connect.click();
    assert.match(await note.textContent(), text);
  }
  await desktop.evaluate(() => { delete window.walletError; });
  await connect.click();
  assert.equal(await desktop.locator('h1').innerText(), 'Vimmers');
  assert.equal(await desktop.locator('#desktop-address').innerText(), address);
  assert(await desktop.locator('#desktop-address').isVisible());
  assert.deepEqual(await reset.boundingBox(), before, 'the desktop wallet button stays in place');
  assert.equal(await note.textContent(), '');
  await desktop.getByRole('button', { name: 'My', exact: true }).click();
  assert.match(await desktop.locator('#shelf-status').textContent(), /samples aren’t owned/);
  assert.equal(await desktop.locator('#drawings li:visible').count(), 0);
  await desktop.keyboard.press('Backspace');
  await connect.waitFor();
  assert(!(await desktop.locator('#desktop-address').isVisible()));
  await desktop.getByRole('button', { name: 'All', exact: true }).click();
  assert.equal(await desktop.locator('#drawings li:visible').count(), 3);

  // Exercise live ownership behavior with a local reader; neither test contacts an RPC or wallet.
  const liveFixture = async route => {
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replace('data-mode="mock"', 'data-mode="live"') });
  };
  await desktop.route(onVimmers, liveFixture);
  await desktop.reload();
  const mine = desktop.getByRole('button', { name: 'My', exact: true });
  await desktop.locator('#wallet-button:enabled').waitFor();
  assert.equal(await desktop.locator('#shelf-status').textContent(), 'Connect to see your wallet’s drawings.');
  assert.equal(await desktop.evaluate(() => window.walletInitialized), undefined, 'no wallet startup without saved state');
  await desktop.keyboard.press('Delete');
  assert.equal(await desktop.evaluate(() => window.walletOpened), undefined);
  await desktop.keyboard.press('Enter');
  await reset.waitFor();
  assert.deepEqual(await desktop.locator('#drawings li:visible h3').allTextContents(), ['Wallet item']);
  await desktop.keyboard.press('Enter');
  assert(await reset.isVisible(), 'Enter on the connected page does not reset the wallet');
  const returningTab = await desktopContext.newPage();
  await fixture(desktop, returningTab);
  await returningTab.route(onVimmers, liveFixture);
  await returningTab.goto(vimmers.href);
  await returningTab.getByRole('button', { name: 'Reset wallet connection', exact: true }).waitFor();
  assert.equal(await returningTab.evaluate(() => window.walletOpened), undefined, 'restoration does not open the wallet');
  const returningDrawings = returningTab.locator('#drawings li:visible h3');
  await returningDrawings.first().waitFor();
  assert.deepEqual(await returningDrawings.allTextContents(), ['Wallet item']);
  await returningTab.close();
  const ownItem = desktop.getByRole('listitem', { name: 'Wallet item', exact: true });
  async function checkOwnItemActions() {
    await ownItem.click();
    const ownOffer = detail.locator('#offer');
    assert(await ownOffer.isHidden() && await ownOffer.isDisabled(), 'cannot offer on own item');
    const stage = await detail.locator('.vimmers-stage').boundingBox();
    const drawBox = await draw.boundingBox();
    assert(Math.abs(drawBox.x - stage.x) < 1 && Math.abs(drawBox.width - stage.width) < 1,
      'Draw fills the preview width when there is no Offer');
    await desktop.keyboard.press('Escape');
    await detail.waitFor({ state: 'hidden' });
  }
  await checkOwnItemActions(); // My
  await all.click();
  assert.deepEqual(await desktop.locator('#drawings li:visible h3').allTextContents(), ['Wallet item', 'Another item']);
  await checkOwnItemActions(); // All
  await desktop.locator('#drawings li').nth(1).click();
  await expectFullWidthDetailActions(detail);
  await offer.hover();
  await desktop.keyboard.press('Enter');
  assert(await offer.isEnabled() && await detail.isVisible(), 'offer placeholder does not leave the drawing');
  await desktop.keyboard.press('h');
  assert(await draw.evaluate(button => button === document.activeElement), 'h moves from Offer to Draw');
  await desktop.keyboard.press('Escape');
  await detail.waitFor({ state: 'hidden' });
  await desktop.locator('#drawings li').nth(1).click();
  const [mintedCanvas] = await Promise.all([desktop.waitForEvent('popup'), draw.click()]);
  await mintedCanvas.waitForURL(url => url.pathname === '/canvas' && url.search === '?from=vimmers' && !url.hash);
  await mintedCanvas.locator('#canvas-loading').waitFor({ state: 'detached', timeout: 60000 });
  assert(await mintedCanvas.locator('#error').isHidden(), 'minted bytes produced a playable script');
  await Promise.all([mintedCanvas.waitForEvent('close'), mintedCanvas.keyboard.down('Escape').catch(error => {
    if (!mintedCanvas.isClosed()) throw error;
  })]);
  await desktop.locator('#drawings li[aria-label="Another item"]:focus').waitFor();
  await reset.waitFor();
  await all.focus();
  await desktop.keyboard.press('k');
  assert.deepEqual(await desktop.locator('#drawings li:visible h3').allTextContents(), ['Wallet item']);

  await desktop.evaluate(() => {
    const dialog = document.createElement('dialog');
    dialog.textContent = 'Wallet dialog';
    document.body.append(dialog);
    dialog.showModal();
  });
  await desktop.keyboard.press('j');
  assert.equal(await mine.getAttribute('aria-pressed'), 'true', 'shortcuts leave filters alone in a modal');
  await desktop.locator('dialog[open]').evaluate(dialog => dialog.remove());

  await desktop.evaluate(() => {
    const input = document.createElement('input');
    input.id = 'wallet-key-fixture';
    input.value = 'ab';
    document.body.append(input);
    input.focus();
    input.setSelectionRange(1, 1);
  });
  const walletKeyFixture = desktop.locator('#wallet-key-fixture');
  await desktop.keyboard.press('Delete');
  assert.equal(await walletKeyFixture.inputValue(), 'a');
  await desktop.keyboard.press('Backspace');
  assert.equal(await walletKeyFixture.inputValue(), '');
  await desktop.keyboard.press('j');
  assert.equal(await walletKeyFixture.inputValue(), 'j');
  assert.equal(await mine.getAttribute('aria-pressed'), 'true', 'typing does not switch filters');
  assert(await reset.isVisible(), 'editing keys leave the wallet connected');
  await walletKeyFixture.evaluate(input => input.remove());
  await desktop.keyboard.press('Delete');
  await connect.waitFor();
  assert.equal(await desktop.locator('#drawings li:visible').count(), 0);
  await mine.focus();
  await desktop.keyboard.press('Enter');
  await reset.waitFor(); // Enter on My connects
  await desktop.keyboard.press('Backspace');
  await connect.waitFor();
  await all.click();
  await move('l', 'Wallet item');
  await desktop.keyboard.press('Enter');
  await expectDetail('Wallet item');
  assert(await offer.isDisabled(), 'disconnected wallets cannot offer');
  await desktop.keyboard.press('Escape');
  assert(await connect.isVisible(), 'Enter on a drawing does not connect');
  await move('h', 'All');
  assert.equal(await all.evaluate(button => getComputedStyle(button).outlineStyle), 'none');
  await desktop.keyboard.press('Enter');
  await reset.waitFor();
  await move('l', 'Wallet item');
  assert.equal(await desktop.locator(':focus').evaluate(card => getComputedStyle(card).outlineStyle), 'solid');
  for (const key of ['Backspace', 'Delete']) {
    await desktop.keyboard.press(key);
    assert(await reset.isVisible(), key + ' on a drawing leaves the wallet connected');
  }
  await move('h', 'All');
  await desktop.keyboard.press('Delete');
  await desktop.locator('#wallet-button:enabled').filter({ hasText: 'Connect' }).waitFor();
  await desktop.reload();
  await desktop.locator('#wallet-button:enabled').waitFor();
  assert(await connect.isVisible(), 'Reset leaves the next visit disconnected');
  assert.equal(await desktop.evaluate(() => window.walletInitialized), undefined);

  await desktop.evaluate(() => localStorage.setItem('ton-connect-storage_bridge-connection', 'expired'));
  await desktop.reload();
  await desktop.locator('#wallet-button:enabled').waitFor();
  assert(await connect.isVisible(), 'an expired session falls back to Connect');
  assert.deepEqual(await desktop.evaluate(() => [window.walletInitialized, window.walletOpened]), [true, undefined]);
  await connect.click();
  await reset.waitFor();

  const phone = await browser.newPage(devices['iPhone 13']);
  phone.setDefaultTimeout(10000);
  if (vimmers.href !== publicVimmers) {
    await phone.route(publicVimmers, route => route.fulfill({ status: 302, headers: { Location: vimmers.href } }));
  }
  for (const path of ['/', '/canvas', '/tour?lesson=2']) {
    await phone.goto(new URL(path, base).href, { waitUntil: 'commit' });
    await phone.waitForURL(onVimmers);
    await phone.getByRole('heading', { name: 'Vimmers', exact: true }).waitFor();
  }
  const manifest = await phone.request.get(new URL('/tonconnect-manifest.json', vimmers).href);
  assert(manifest.ok());
  assert.equal((await manifest.json()).name, 'Vimmers');
  await fixture(phone);
  await phone.reload();
  const mobileTitle = phone.locator('h1');
  const mobileButton = phone.locator('#wallet-button');
  const mobileBefore = await mobileButton.boundingBox();
  assert.equal(await mobileTitle.innerText(), 'Vimmers');
  const phoneFilters = phone.getByRole('group', { name: 'Filter drawings' });
  const phoneAll = phoneFilters.getByRole('button', { name: 'All', exact: true });
  const phoneMy = phoneFilters.getByRole('button', { name: 'My', exact: true });
  assert.deepEqual(await phoneFilters.getByRole('button').allTextContents(), ['My', 'All']);
  assert.equal(await phoneMy.getAttribute('aria-pressed'), 'true');
  async function expectPhoneDrawingRows() {
    const cdp = await phone.context().newCDPSession(phone);
    try {
      const touch = (type, x, y) => cdp.send('Input.dispatchTouchEvent', {
        type, touchPoints: x === undefined ? [] : [{ x, y }],
      });
      async function drag(x, y, dx, dy) {
        await touch('touchStart', x, y);
        for (const fraction of [.25, .5, 1]) await touch('touchMove', x + dx * fraction, y + dy * fraction);
      }
      const viewport = phone.locator('.shelf-viewport.has-pager');
      const wrapper = viewport.locator('.swiper-wrapper');
      const myPanel = wrapper.locator('.swiper-slide').first();
      const allPanel = wrapper.locator('.swiper-slide').last();
      await allPanel.locator('li').nth(2).waitFor({ state: 'attached' });
      await phone.waitForFunction(() => {
        const pager = document.querySelector('.shelf-viewport').swiper;
        return !pager.animating && Math.abs(pager.getTranslate()) < 1;
      });
      const shelf = await viewport.boundingBox();
      const startX = shelf.x + 230, startY = shelf.y + 75;
      const allCard = await allPanel.locator('li').first().elementHandle();
      assert.equal(await allPanel.locator('li').count(), 3, 'All is rendered before the first swipe');
      assert(await allPanel.evaluate(panel => panel.inert), 'offscreen cards are not interactive');
      await drag(startX, startY, -60, 0);
      assert.equal(await phoneMy.getAttribute('aria-pressed'), 'true', 'dragging does not yet switch filters');
      const offset = (await myPanel.boundingBox()).x - shelf.x;
      assert(offset < -10 && offset >= -62, `My follows the finger (offset ${offset})`);
      assert(Math.abs((await allPanel.boundingBox()).x - (shelf.x + shelf.width + offset)) < 2,
        'All slides in beside My');
      assert(await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the slides do not widen the page');
      assert.equal(await viewport.evaluate(el => getComputedStyle(el).overflowY), 'visible',
        'the empty My shelf does not cut off the taller incoming shelf');
      async function expectCancelledDrag() {
        await phone.waitForFunction(() => {
          const el = document.querySelector('.shelf-viewport');
          return Math.abs(el.swiper.getTranslate()) < 1 && getComputedStyle(el).overflowY === 'clip';
        });
        assert.equal(await phoneMy.getAttribute('aria-pressed'), 'true', 'cancelling the drag leaves My selected');
        assert(Math.abs((await viewport.boundingBox()).height - shelf.height) < 1);
      }
      await touch('touchCancel');
      await expectCancelledDrag();
      await drag(startX, startY, -100, 0);
      await viewport.evaluate(el => {
        const { pointerId, touchId } = el.swiper.touchEventsData;
        if (pointerId == null || touchId == null) throw new Error('Expected an active touch pointer');
        el.dispatchEvent(new PointerEvent('pointercancel', { bubbles: true, pointerId, pointerType: 'touch' }));
      });
      await expectCancelledDrag(); // No matching touchcancel or touchend has arrived yet.
      await touch('touchEnd');
      await drag(startX, startY, -60, 0);
      await touch('touchEnd');
      await phone.locator('#all-items[aria-pressed="true"]').waitFor();
      await phone.waitForFunction(() => !document.querySelector('.shelf-viewport').swiper.animating);
      assert(await allCard.evaluate(card => card.isConnected && !card.closest('.swiper-slide').inert),
        'the same card is interactive after the swipe');

      const drawing = await allPanel.locator('li').first().boundingBox();
      const x = drawing.x + 130, y = drawing.y + 125;
      await drag(x, y, 35, 0);
      await phone.waitForTimeout(320); // Past Swiper's short-flick window.
      await touch('touchEnd');
      await phone.waitForFunction(() => !document.querySelector('.shelf-viewport').swiper.animating);
      assert.equal(await phoneAll.getAttribute('aria-pressed'), 'true', 'a short, slow drag leaves All selected');
      assert(await phone.locator('#drawing-detail').isHidden(), 'a short drag does not open the drawing');

      await drag(x, y, 120, 0);
      await touch('touchEnd');
      await phone.locator('#my-items[aria-pressed="true"]').waitFor();
      await phone.waitForFunction(() => !document.querySelector('.shelf-viewport').swiper.animating);
      assert(await phone.locator('#drawing-detail').isHidden(), 'swiping a drawing does not open it');
      assert(Math.abs((await viewport.boundingBox()).height - shelf.height) < 1,
        'the taller inactive All shelf does not set the height of My');

      await phone.emulateMedia({ reducedMotion: 'reduce' });
      await phone.waitForFunction(() => document.querySelector('.shelf-viewport').swiper.params.speed === 0);
      await drag(startX, startY, -120, 0);
      await touch('touchEnd');
      assert.equal(await phoneAll.getAttribute('aria-pressed'), 'true', 'swipe still works with reduced motion');
      assert.equal(await wrapper.evaluate(panel => getComputedStyle(panel).transitionDuration), '0s');
      await phone.emulateMedia({ reducedMotion: 'no-preference' });

      await drag(x, y, 15, -140);
      await touch('touchEnd');
      await phone.waitForFunction(() => window.scrollY > 0);
      assert.equal(await phoneAll.getAttribute('aria-pressed'), 'true', 'vertical scrolling leaves All selected');
      await phone.evaluate(() => window.scrollTo(0, 0));
    } finally {
      await cdp.detach();
    }
    await phoneAll.tap();
    await expectSingleDrawingColumn(phone);
    const firstDrawing = phone.locator('#drawings li:visible').first();
    await firstDrawing.focus();
    await phone.keyboard.press('Escape');
    assert(await phoneAll.evaluate(button => button === document.activeElement), 'Escape returns focus to the phone switch');
    await firstDrawing.tap();
    const card = phone.locator('#drawing-detail');
    await expectFullWidthDetailActions(card);
    await phone.touchscreen.tap(2, 2);
    await card.waitFor({ state: 'hidden' });
    await phoneMy.click();
  }
  await expectFilterWidths(phoneFilters, 2);
  await phoneFilters.evaluate(row => {
    const button = document.createElement('button');
    button.textContent = 'Third filter';
    row.append(button);
  });
  await expectFilterWidths(phoneFilters, 3);
  await phoneFilters.getByRole('button', { name: 'Third filter' }).evaluate(button => button.remove());
  await expectPhoneDrawingRows();
  await mobileButton.click();
  assert.equal(await mobileTitle.innerText(), address);
  assert.equal(await mobileButton.textContent(), 'Reset');
  assert.deepEqual(await mobileButton.boundingBox(), mobileBefore, 'the phone wallet button stays in place');
  assert(!(await phone.locator('#desktop-address').isVisible()));
  await phone.setViewportSize({ width: 844, height: 390 });
  assert.equal(await mobileTitle.innerText(), address, 'landscape phones retain the mobile header');
  await expectFilterWidths(phoneFilters, 2);
  await expectPhoneDrawingRows();
  await mobileButton.click();
  assert.equal(await mobileTitle.innerText(), 'Vimmers');
  await phone.route(home, route => route.fulfill({ contentType: 'text/html', body: '<title>Home</title>' }));
  await phone.keyboard.press('Escape');
  await phone.waitForURL(home);
  console.log('Phone redirects and gallery swipes, wallet layouts and restoration, keyboard shortcuts, wallet errors, and Vimmers ownership verified');
} finally {
  await browser.close();
}
