import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { chromium } from 'playwright';
import { assetManifest } from '../lib/build-identity.mjs';
import { installProbe } from '../lib/browser-probe.mjs';

const base = new URL('/', process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const manifest = await assetManifest(base);
const wasm = manifest['vimmer_bg.wasm'];
const glue = manifest['vimmer.js'];
const wad = manifest['assets/doom/freedoom1.wad.zlib'];
assert(wasm && glue, 'Expected a fingerprinted web build');
const encoded = await fetch(new URL(wasm, base), { method: 'HEAD', headers: { 'Accept-Encoding': 'br, gzip' } });
assert.equal(encoded.status, 200, 'full asset requests must be cacheable; use Caddy 2.11+ for sidecars');
assert.match(encoded.headers.get('content-type'), /^application\/wasm\b/);
assert.match(encoded.headers.get('cache-control'), /max-age=31536000.*immutable/);
assert.match(encoded.headers.get('vary'), /Accept-Encoding/i);
assert.match(encoded.headers.get('content-encoding'), /^(gzip|br)$/);
for (const path of [
  '/',
  '/canvas',
  '/tour',
  '/gallery',
  '/status',
  '/privacy',
  '/terms',
  '/license',
  '/asset-manifest.json',
]) {
  const response = await fetch(new URL(path, base), { method: 'HEAD' });
  assert.equal(response.status, 200, path);
  assert.match(response.headers.get('cache-control'), /no-cache/);
}
for (const path of ['/guides', '/guides/', '/guides/index.html']) {
  assert.equal((await fetch(new URL(path, base), { redirect: 'manual' })).status, 404, path);
}

// Incognito contexts can give individual large assets a small cache budget.
// Use a disposable regular profile with space for both the Wasm and the IWAD.
const profile = await mkdtemp(join(tmpdir(), 'vimmer-cache-'));
let browser;
try {
  browser = await chromium.launchPersistentContext(profile, {
    channel: 'chrome',
    headless: true,
    viewport: { width: 960, height: 640 },
    args: ['--disk-cache-size=134217728'],
  });
  const [page] = browser.pages();
  const doomErrors = [];
  page.on('console', message => {
    if (message.text().includes('Cannot open Vimmerdoom')) doomErrors.push(message.text());
  });
  await page.addInitScript(installProbe);
  await page.addInitScript(wad => {
    window.__doomFetches = [];
    window.__nameSections = [];
    const get = window.fetch.bind(window);
    window.fetch = (input, options) => {
      const url = new URL(input instanceof Request ? input.url : input, location.href);
      if (url.pathname !== wad) return get(input, options);
      const attempt = { aborted: false, complete: false };
      window.__doomFetches.push(attempt);
      if (window.__doomOutcome === 'fail') return Promise.reject(new Error('test failed download'));
      if (window.__doomOutcome === 'wait')
        return new Promise((_resolve, reject) => {
          options.signal.addEventListener(
            'abort',
            () => {
              attempt.aborted = true;
              reject(new DOMException('test canceled download', 'AbortError'));
            },
            { once: true },
          );
        });
      return get(input, options).then(response => {
        attempt.complete = response.ok;
        return response;
      });
    };
    for (const name of ['instantiate', 'instantiateStreaming']) {
      const instantiate = WebAssembly[name];
      WebAssembly[name] = async (...args) => {
        const result = await instantiate.apply(WebAssembly, args);
        if (result.module) window.__nameSections.push(WebAssembly.Module.customSections(result.module, 'name').length);
        return result;
      };
    }
  }, wad ?? null);
  const memory = () => page.evaluate(() => window.__vimmerProbe.memories.reduce((n, m) => n + m.buffer.byteLength, 0));
  const bytesSent = name =>
    page.evaluate(
      name =>
        performance
          .getEntriesByName(new URL(name, location.href).href)
          .filter(entry => entry.entryType === 'resource')
          .at(-1)?.transferSize,
      name,
    );
  const canvas = async (path = '/canvas') => {
    await page.goto(new URL(path, base).href);
    await page.waitForFunction(() => window.__vimmerProbe.firstDrawMs != null, null, { timeout: 90000 });
    assert(await page.locator('#error').isHidden());
    await page.locator('canvas').focus();
    assert.deepEqual(await page.evaluate(() => window.__nameSections), [0]);
  };
  const tap = async key => {
    await page.keyboard.press(key, { delay: 80 });
    await page.waitForTimeout(140);
  };
  const paste = async () => {
    await page.evaluate(() => {
      window.__vimmerClipboard = 'doom';
    });
    await tap('Control+v');
  };
  const status = page.locator('#doom-status');
  const waitForFetches = n => page.waitForFunction(n => window.__doomFetches.length === n, n, { timeout: 12000 });
  const verifySession = async () => {
    await tap('Escape');
    await Promise.all([
      page.waitForEvent('console', { predicate: msg => msg.text().includes('Freedoom: Phase 1'), timeout: 8000 }),
      tap('l'),
    ]);
  };
  const outcome = value =>
    page.evaluate(value => {
      window.__doomOutcome = value;
    }, value);

  await canvas();
  const coldWasm = await bytesSent(wasm);
  assert(coldWasm > 0);
  await page.goto(base.href);
  await canvas('/canvas?deployment=warm');
  assert.equal(await bytesSent(wasm), 0, 'warm canvas should reuse immutable Wasm without transfer');
  assert.equal(await bytesSent(glue), 0, 'warm canvas should reuse its matching JS without transfer');
  assert.equal(await page.evaluate(() => window.__doomFetches.length), 0);
  if (wad) {
    await paste();
    assert.equal(await page.evaluate(() => window.__doomFetches.length), 0, 'no download outside the widest map');
    for (let i = 0; i < 3; i++) await tap('=');
    await page.keyboard.press('=', { delay: 1250 });
    for (let i = 0; i < 7; i++) await tap('-');
    const before = await memory();

    await outcome('wait');
    await paste();
    await waitForFetches(1);
    assert(await status.isVisible());
    assert.match(await status.textContent(), /Doom loading/);
    await tap('Shift+Escape');
    await page.waitForFunction(() => window.__doomFetches[0].aborted);
    assert(await status.isHidden());
    assert((await memory()) - before < 10_000_000, 'canceling an unread download must not allocate the WAD');

    await outcome('fail');
    await Promise.all([
      page.waitForEvent('console', { predicate: msg => msg.text().includes('Doom download failed'), timeout: 8000 }),
      paste(),
    ]);
    await waitForFetches(2);
    assert(await status.isVisible());
    assert.match(await status.textContent(), /R retry/);
    await outcome('download');
    await tap('r');
    await waitForFetches(3);
    await page.waitForFunction(
      before => window.__vimmerProbe.memories[0].buffer.byteLength > before + 24_000_000,
      before,
    );
    assert((await bytesSent(wad)) >= 10_225_680);
    await verifySession();
    assert(await status.isHidden());
    const active = await memory();
    await tap('Shift+Escape');
    const exit = await memory();
    await paste();
    await waitForFetches(4);
    await page.waitForFunction(() => window.__doomFetches[3].complete);
    await page.waitForTimeout(550);
    assert.equal(await bytesSent(wad), 0, 'reopening Doom should use the browser cache');
    await verifySession();
    assert.equal(doomErrors.length, 1, 'only the intentionally failed fetch should report an error');
    const reopened = await memory();
    await tap('Shift+Escape');
    console.log('Wasm linear-memory bytes (not total browser memory):', { before, active, exit, reopened });
  }
  assert.deepEqual(await page.evaluate(() => window.__vimmerProbe.runtimeErrors), []);
  console.log(
    `PASS: stripped Wasm, ${encoded.headers.get('content-encoding')} serving, immutable warm load${wad ? ', Doom admission, cancellation, retry and cache reuse' : ''}`,
  );
} finally {
  await browser?.close();
  await rm(profile, { recursive: true, force: true });
}
