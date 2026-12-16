// With server.mjs running, check all routes without a live chain or wallet.
import assert from 'node:assert/strict';
import { chromium } from 'playwright';
import { gallery } from './catalog.mjs';

const origin = `http://127.0.0.1:${Number(process.argv[2] || 4173)}`;
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  for (const mobile of [false, true]) {
    const page = await browser.newPage(mobile ? {
      viewport: {width:390, height:844}, isMobile:true, hasTouch:true,
      userAgent:'Mozilla/5.0 (iPhone; CPU iPhone OS 16_0 like Mac OS X) Mobile/15E148 Safari/604.1',
    } : {viewport:{width:1280, height:900}});
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    page.on('request', request => {
      if (!request.url().startsWith(origin + '/')) errors.push(request.url());
    });
    page.on('response', response => {
      if (!response.ok() && response.status() !== 304) errors.push(response.url());
    });
    await page.goto(origin);
    const paths = await page.locator('section a').evaluateAll(links=>links.map(link=>link.pathname));
    assert(paths.includes('/mint/invalid-drawing') && paths.includes('/export/unfinished'));
    assert.equal(new Set(paths).size, paths.length);
    await page.getByRole('searchbox').fill('Drawing too complex');
    assert.equal(await page.locator('section a:visible').count(), 1);
    const duplicates = ['getter','stack','uncertain','approving','declined'].map(key=>'/mint/'+key);
    assert(duplicates.every(path=>!paths.includes(path)));
    const warnings = [];
    page.on('console', msg=>{ if (msg.type()==='warning') warnings.push(msg.text()); });
    for (const path of [...paths,...duplicates]) {
      warnings.length = 0;
      await page.goto(origin + path);
      await page.waitForFunction(()=>document.documentElement.dataset.snapshot);
      assert.equal(await page.locator('html').getAttribute('data-snapshot'), 'ready', path);
      assert.deepEqual(errors, [], path);
      if (path.startsWith('/mint/')) {
        const narrow = mobile && path === '/mint/invalid-name';
        if (narrow) await page.setViewportSize({width:320, height:844});
        for (const note of await page.locator('#draft-note:visible:not(:has(dl)), #draft-storage-note:visible, #canvas-note:visible').all()) {
          assert.doesNotMatch(await note.innerText(), /\.$/, path);
          assert(await note.evaluate(el => {
            const range = document.createRange();
            range.selectNodeContents(el.querySelector('.name-hint') ?? el);
            return range.getClientRects().length <= 1 && el.scrollWidth <= el.clientWidth;
          }), path);
        }
        if (narrow) await page.setViewportSize({width:390, height:844});
        const key = path.slice(6);
        const diagnostic = {rpc:'HTTP 429', getter:'get_config', stack:'TON stack number',
          'invalid-drawing':'mint VMA too large', 'duplicate-name':'NAME_CLAIMED'}[key];
        if (diagnostic) assert(warnings.some(line=>line.includes(diagnostic)), path);
        const example = {getter:'rpc', stack:'rpc', uncertain:'confirming', approving:'confirming'}[key] ?? key;
        if (['invalid-drawing','checking','invalid-name','duplicate-name','duplicate-drawing','paused',
          'rpc','changed','unreachable','confirming','preview-error'].includes(example)) {
          assert.equal(await page.locator('#draft-note').innerText(), gallery.mint[example], path);
        }
      } else if (path==='/export/unfinished') {
        assert(await page.locator('#drawing-preview svg').isVisible());
        assert.equal(await page.locator('#drawing-export button:visible').count(), 0);
      } else if (path==='/tour/wrong') {
        assert.match(await page.locator('.practice:visible .practice-status').innerText(), /Not quite/);
      }
    }
    console.log(`${mobile?'Phone':'Desktop'}: ${paths.length} snapshots passed`);
    await page.close();
  }
} finally {
  await browser.close();
}
