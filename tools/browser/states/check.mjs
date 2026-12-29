// With server.mjs running, check all routes without a live chain or wallet.
import assert from 'node:assert/strict';
import { chromium } from 'playwright';
import { domain, gallery, galleryErrors, site, webglScreens } from './catalog.mjs';

const origin = `http://127.0.0.1:${Number(process.argv[2] || 4173)}`;
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  for (const mobile of [false, true]) {
    const page = await browser.newPage(
      mobile
        ? {
            viewport: { width: 390, height: 844 },
            isMobile: true,
            hasTouch: true,
            userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 16_0 like Mac OS X) Mobile/15E148 Safari/604.1',
          }
        : { viewport: { width: 1280, height: 900 } },
    );
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    page.on('request', request => {
      if (!request.url().startsWith(origin + '/')) errors.push(request.url());
    });
    page.on('response', response => {
      if (!response.ok() && response.status() !== 304) errors.push(response.url());
    });
    await page.goto(origin);
    const paths = await page.locator('section a').evaluateAll(links => links.map(link => link.pathname));
    assert(paths.includes('/mint/invalid-drawing') && paths.includes('/export/unfinished'));
    assert.equal(new Set(paths).size, paths.length);
    for (const state of Object.keys(webglScreens)) assert(paths.includes('/canvas/' + state));
    assert.deepEqual(paths.filter(path => path.startsWith('/text/')).sort(), [
      '/text/busy',
      '/text/multiline',
      '/text/recording',
      '/text/render',
      '/text/size',
      '/text/symbol',
    ]);
    await page.getByRole('searchbox').fill('Drawing too complex to export');
    assert.equal(await page.locator('section a:visible').count(), 1);
    const duplicates = ['getter', 'stack', 'uncertain', 'approving', 'declined'].map(key => '/mint/' + key);
    assert(duplicates.every(path => !paths.includes(path)));
    const labelStyle = el => {
      const s = getComputedStyle(el);
      return [s.fontFamily, s.fontSize, s.fontWeight, s.lineHeight, s.color, s.padding];
    };
    await page.goto(origin + '/canvas/loading');
    const loading = page.locator('#canvas-loading p');
    assert.equal(await loading.textContent(), 'Loading…');
    const canvasLabel = await loading.evaluate(labelStyle);
    await page.goto(origin + '/gallery/unconfigured');
    const shelf = page.locator('#shelf-status');
    await shelf.waitFor({ state: 'visible' });
    const noticeStyle = await shelf.evaluate(labelStyle);
    const offset = el => el.getBoundingClientRect().top - el.parentElement.getBoundingClientRect().top;
    const shelfOffset = await shelf.evaluate(offset);
    const warnings = [];
    page.on('console', msg => {
      if (msg.type() === 'warning') warnings.push(msg.text());
    });
    for (const path of [...paths, ...duplicates]) {
      warnings.length = 0;
      await page.goto(origin + path);
      await page.waitForFunction(() => document.documentElement.dataset.snapshot);
      assert.equal(await page.locator('html').getAttribute('data-snapshot'), 'ready', path);
      assert.deepEqual(errors, [], path);
      const [, group, state] = path.split('/');
      const webgl = group === 'canvas' && Object.hasOwn(webglScreens, state);
      if (path === '/home/missing' || path === '/gallery/missing') {
        assert(await page.getByRole('img', { name: 'Sad Vimmy' }).isVisible());
        assert.equal(await page.getByRole('link', { name: domain + ' →', exact: true }).getAttribute('href'), '/');
        await Promise.all([page.waitForURL(origin + '/'), page.keyboard.press(mobile ? 'Escape' : 'Enter')]);
        continue;
      }
      if (path === '/wallet/network') {
        const notice = page.locator('#wallet-note');
        assert.equal(await notice.textContent(), 'Switch to a testnet wallet');
        const n = await notice.boundingBox(),
          button = await page.locator('#wallet-button').boundingBox();
        assert(
          mobile
            ? Math.abs(n.x + n.width - button.x - button.width) < 1 && n.y >= button.y + button.height
            : Math.abs(n.y + n.height / 2 - button.y - button.height / 2) < 1 && n.x + n.width < button.x,
          path,
        );
      }
      if (group === 'names') {
        const [variant, size] = state.split('-');
        const name = page.locator(variant === 'adaptive' ? '#mock-name' : '#reveal-name');
        const full = await page.locator('#drawings li:visible h3').first().textContent();
        assert.equal(full.length, Number(size));
        const fits = () =>
          name.evaluate(el => {
            const range = document.createRange();
            range.selectNodeContents(el);
            return range.getClientRects().length === 1 && el.parentElement.scrollWidth <= el.parentElement.clientWidth;
          });
        assert(await fits(), path);
        const initial = await name.textContent();
        if (variant === 'reveal' && initial.includes('…')) {
          const toggle = () => (mobile ? name.tap() : name.click());
          await toggle();
          assert.equal(await name.textContent(), full);
          assert(await name.evaluate(el => el.scrollWidth <= el.parentElement.clientWidth), path);
          await toggle();
          assert.equal(await name.textContent(), initial);
        } else {
          assert.equal(initial, full);
          assert(variant === 'adaptive' || size !== '64', path);
        }
        assert(await page.locator('#detail-ton').isVisible());
      }
      if (Object.hasOwn(gallery, group)) {
        const notices = page.locator(
          '.shelf-status, #wallet-note, #draw-note, #canvas-note, #draft-storage-note, #draft-note:not(:has(dl))',
        );
        for (const notice of await notices.all()) {
          const message = await notice.textContent();
          if (!message) continue;
          assert.doesNotMatch(message, /\.$/, path);
          assert.deepEqual(await notice.evaluate(labelStyle), noticeStyle, path);
        }
        if (path === '/gallery/noscript') {
          assert.equal(await page.locator('.shelf-status:visible').evaluate(offset), shelfOffset);
        }
        const preview = {
          '/gallery/preview': '#drawings .preview-message',
          '/drawing/preview': '#detail-picture .preview-message',
          '/mint/preview-error': '#draft-picture .preview-message',
          '/mint/preview-loading': '#draft-picture .preview-loading',
        }[path];
        if (preview) {
          const label = page.locator(preview).first();
          assert.deepEqual(await label.evaluate(labelStyle), canvasLabel, path);
          assert(
            await label.evaluate(el => {
              const style = getComputedStyle(el);
              if (
                style.backgroundImage !== 'none' ||
                style.backgroundColor !== getComputedStyle(el.parentElement).backgroundColor
              )
                return false;
              const r = el.getBoundingClientRect(),
                p = el.parentElement.getBoundingClientRect();
              return (
                Math.abs(r.left + r.right - p.left - p.right) <= 1 && Math.abs(r.top + r.bottom - p.top - p.bottom) <= 1
              );
            }),
            path,
          );
        }
        if ((group === 'gallery' && (galleryErrors[state] || state === 'unavailable')) || path === '/find/error') {
          assert.equal(await page.locator('#shelf-status').innerText(), gallery[group][state], path);
          assert.equal(await page.locator('#retry-page').count(), 0);
          if (mobile && path === '/gallery/error') {
            await page.setViewportSize({ width: 320, height: 844 });
            assert.equal(await page.locator('#shelf-status .load-error').evaluate(el => el.getClientRects().length), 1);
            await page.setViewportSize({ width: 390, height: 844 });
          }
        }
        if (state === 'canvas-error') {
          const draft = group === 'mint';
          const warning = page.locator(draft ? '#canvas-note' : '#draw-note');
          assert.equal(await warning.innerText(), 'Allow pop-ups to open Canvas');
          await page.locator(draft ? '#discard-draft' : '#detail-ton').focus();
          assert.equal(await warning.textContent(), '');
        }
      }
      if (path.startsWith('/mint/')) {
        const narrow = mobile && ['/mint/invalid-name', '/mint/paused'].includes(path);
        if (narrow) await page.setViewportSize({ width: 320, height: 844 });
        for (const note of await page
          .locator('#draft-note:visible:not(:has(dl)), #draft-storage-note:visible, #canvas-note:visible')
          .all()) {
          assert.doesNotMatch(await note.innerText(), /\.$/, path);
          assert(
            await note.evaluate(el => {
              const range = document.createRange();
              range.selectNodeContents(el.querySelector('.long-hint') ?? el);
              return range.getClientRects().length <= 1 && el.scrollWidth <= el.clientWidth;
            }),
            path,
          );
        }
        if (narrow) await page.setViewportSize({ width: 390, height: 844 });
        const key = path.slice(6);
        const diagnostic = {
          rpc: 'HTTP 429',
          getter: 'get_config',
          stack: 'TON stack number',
          'invalid-drawing': 'mint VMA too large',
          'duplicate-name': 'NAME_CLAIMED',
        }[key];
        if (diagnostic)
          assert(
            warnings.some(line => line.includes(diagnostic)),
            path,
          );
        const example = { getter: 'rpc', stack: 'rpc', uncertain: 'confirming', approving: 'confirming' }[key] ?? key;
        if (
          [
            'invalid-drawing',
            'checking',
            'invalid-name',
            'duplicate-name',
            'duplicate-drawing',
            'paused',
            'rpc',
            'changed',
            'unreachable',
            'confirming',
          ].includes(example)
        ) {
          assert.equal(await page.locator('#draft-note').innerText(), gallery.mint[example], path);
        }
        if (key === 'transition') {
          assert.equal(await page.locator('#draft-note').innerText(), gallery.mint.confirming);
          const picture = await page.locator('#draft-picture').boundingBox();
          await page.locator('#drawing-detail[open] #detail-ton').waitFor();
          assert.deepEqual(await page.locator('#detail-picture').boundingBox(), picture);
          assert.deepEqual(errors, [], path);
        }
        if (key === 'preview-error') {
          assert.equal(await page.locator('#draft-picture').innerText(), 'Invalid drawing');
          assert.equal(await page.locator('#draft-note').textContent(), '');
          assert(await page.locator('#draft-action').isDisabled());
        }
        if (key === 'preview-loading') {
          assert.equal(await page.locator('#draft-picture').innerText(), 'Loading…');
          assert.equal(await page.locator('#draft-picture svg path').count(), 0);
          assert.equal(await page.locator('#draft-picture').getAttribute('aria-disabled'), 'true');
          assert(await page.locator('#draft-action').isDisabled());
        }
      } else if (
        (group === 'text' && !['recording', 'multiline'].includes(state)) ||
        webgl ||
        path === '/canvas/missing'
      ) {
        const note = page.locator(group === 'text' ? '#canvas-text output' : webgl ? 'h1' : '#error');
        assert.equal(await note.textContent(), webgl ? site.canvas.error : site[group][state], path);
        assert(!site[group][state].endsWith('.'), path);
        if (mobile) await page.setViewportSize({ width: 320, height: 844 });
        assert(
          await note.evaluate(el => {
            const range = document.createRange();
            range.selectNodeContents(el);
            return range.getClientRects().length === 1 && el.scrollWidth <= el.clientWidth;
          }),
          path,
        );
        if (mobile) await page.setViewportSize({ width: 390, height: 844 });
        if (webgl) {
          if (state === 'error') assert.equal(await page.locator('main p').textContent(), 'Vimmy needs WebGL2 to draw');
          const name =
            state === 'glance'
              ? 'Teary Vimmy looking across a broken heart at the WebGL logo'
              : state === 'heart'
                ? 'Crying Vimmy, a broken heart and the WebGL logo'
                : 'Sad Vimmy';
          assert(await page.getByRole('img', { name }).isVisible());
          assert.equal(await page.getByRole('link', { name: domain + ' →', exact: true }).getAttribute('href'), '/');
          await Promise.all([page.waitForURL(origin + '/'), page.keyboard.press(mobile ? 'Escape' : 'Enter')]);
        }
      } else if (group === 'export') {
        const dialog = page.locator('#drawing-export');
        const ready = state === 'ready' || state === 'copied';
        assert.equal(await dialog.locator('button:visible').count(), ready ? 3 : 0, path);
        assert.equal(
          await dialog.locator('#drawing-preview svg').isVisible(),
          !['empty', 'preparing', 'preview'].includes(state),
          path,
        );
        const note = dialog.locator('[role=status]');
        assert.equal(await note.textContent(), ready ? '' : site.export[state], path);
        if (mobile && ['complex', 'failed', 'unfinished'].includes(state)) {
          await page.setViewportSize({ width: 320, height: 844 });
          assert(
            await note.evaluate(el => {
              const range = document.createRange();
              range.selectNodeContents(el);
              return range.getClientRects().length === 1;
            }),
            path,
          );
          await page.setViewportSize({ width: 390, height: 844 });
        }
      } else if (path === '/tour/wrong') {
        assert.match(await page.locator('.practice:visible .practice-status').innerText(), /Not quite/);
      }
    }
    console.log(`${mobile ? 'Phone' : 'Desktop'}: ${paths.length} snapshots passed`);
    await page.close();
  }
} finally {
  await browser.close();
}
