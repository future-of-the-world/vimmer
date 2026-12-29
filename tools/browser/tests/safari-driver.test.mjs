import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { gzipSync } from 'node:zlib';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { launchSafari } from '../lib/safari-driver.mjs';
import { launchFirefoxStock } from '../lib/firefox-driver.mjs';

async function withDriver(run, stock = false) {
  const requests = [];
  const server = createServer(async (req, res) => {
    let text = '';
    for await (const chunk of req) text += chunk;
    requests.push({ method: req.method, url: req.url, body: text ? JSON.parse(text) : null });
    const body = requests.at(-1).body;
    const value =
      req.url === '/session'
        ? { sessionId: 'fixture', capabilities: { browserVersion: 'mock' } }
        : req.url.endsWith('/execute/async')
          ? body.script.includes('intentional-script-error')
            ? { ok: false, error: 'intentional-script-error' }
            : { ok: true, value: { innerWidth: 960, innerHeight: 640, outerWidth: 960, outerHeight: 640 } }
          : null;
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ value }));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const output = await mkdtemp(path.join(os.tmpdir(), 'vimmer-driver-test-'));
  const variable = stock ? 'VIMMER_FIREFOX_DRIVER' : 'VIMMER_SAFARI_DRIVER';
  const previous = process.env[variable];
  process.env[variable] = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await (stock ? launchFirefoxStock : launchSafari)({ output, run: 0, headless: false });
    const context = await browser.newContext({ viewport: { width: 960, height: 640 } });
    const page = await context.newPage();
    await run(page, requests, { context, output, browser });
  } finally {
    await browser?.close();
    if (previous === undefined) delete process.env[variable];
    else process.env[variable] = previous;
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
    await rm(output, { recursive: true, force: true });
  }
}

test('ordinary Safari presses batch down/pause/up, releasing chords in reverse order', async () => {
  await withDriver(async (page, requests) => {
    await page.keyboard.press('h', { delay: 80 });
    await page.keyboard.press('Control+v', { delay: 40 });
    await page.keyboard.press('Delete');
    const actions = requests.filter(r => r.url.endsWith('/actions')).map(r => r.body.actions[0].actions);
    assert.deepEqual(actions, [
      [
        { type: 'keyDown', value: 'h' },
        { type: 'pause', duration: 80 },
        { type: 'keyUp', value: 'h' },
      ],
      [
        { type: 'keyDown', value: '\uE009' },
        { type: 'keyDown', value: 'v' },
        { type: 'pause', duration: 40 },
        { type: 'keyUp', value: 'v' },
        { type: 'keyUp', value: '\uE009' },
      ],
      [
        { type: 'keyDown', value: '\uE017' },
        { type: 'pause', duration: 0 },
        { type: 'keyUp', value: '\uE017' },
      ],
    ]);
  });
});

test('separate key edges require explicit diagnostic opt-in', async () => {
  await withDriver(async (page, requests) => {
    await page.keyboard.press('l', { batch: false });
    const actions = requests.filter(r => r.url.endsWith('/actions')).map(r => r.body.actions[0].actions);
    assert.deepEqual(actions, [[{ type: 'keyDown', value: 'l' }], [{ type: 'keyUp', value: 'l' }]]);
  });
});

test('stock Firefox selects its explicit binary and preserves separate hold edges', async () => {
  await withDriver(async (page, requests, { browser }) => {
    assert.equal(browser.browserType().name(), 'firefox-stock');
    assert.equal(browser.provenance.transport, 'W3C WebDriver');
    const capabilities = requests[0].body.capabilities.alwaysMatch;
    assert.equal(capabilities.browserName, 'firefox');
    assert.equal(
      capabilities['moz:firefoxOptions'].binary,
      process.env.VIMMER_FIREFOX_BINARY || '/Applications/Firefox.app/Contents/MacOS/firefox',
    );
    await page.keyboard.down('i');
    await page.keyboard.up('i');
    const actions = requests.filter(r => r.url.endsWith('/actions')).map(r => r.body.actions[0].actions);
    assert.deepEqual(actions, [[{ type: 'keyDown', value: 'i' }], [{ type: 'keyUp', value: 'i' }]]);
  }, true);
});

test('macOS stock Firefox refuses app-wide focus when WebDriver supplies no PID', {
  skip: process.platform !== 'darwin',
}, async () => {
  await withDriver(async page => {
    await assert.rejects(page.bringToFront(), /needs a valid WebDriver moz:processID/);
  }, true);
});

test('a failed WebDriver constructor deletes the session before losing its handle', async () => {
  const requests = [];
  const server = createServer((req, res) => {
    requests.push(req.url);
    const failed = req.url.endsWith('/timeouts');
    res.writeHead(failed ? 500 : 200, { 'Content-Type': 'application/json' });
    res.end(
      JSON.stringify({
        value: failed
          ? { error: 'unknown error', message: 'setup failed' }
          : req.url === '/session'
            ? { sessionId: 'fixture', capabilities: {} }
            : null,
      }),
    );
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const previous = process.env.VIMMER_FIREFOX_DRIVER;
  process.env.VIMMER_FIREFOX_DRIVER = `http://127.0.0.1:${server.address().port}`;
  try {
    await assert.rejects(launchFirefoxStock({ output: os.tmpdir(), run: 0, headless: false }), /setup failed/);
    assert.equal(requests.at(-1), '/session/fixture');
  } finally {
    if (previous === undefined) delete process.env.VIMMER_FIREFOX_DRIVER;
    else process.env.VIMMER_FIREFOX_DRIVER = previous;
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});

test('closing a stock session cancels waits and is idempotent during interruption', async () => {
  await withDriver(async (page, requests, { browser }) => {
    const cancelled = assert.rejects(page.waitForTimeout(60000), { name: 'AbortError' });
    await Promise.all([browser.close(), browser.close(), cancelled]);
    assert.equal(requests.filter(r => r.method === 'DELETE' && r.url === '/session/fixture').length, 1);
  }, true);
});

test('script errors are not confused with WebDriver protocol errors', async () => {
  await withDriver(async page => {
    await assert.rejects(
      page.evaluate(() => {
        throw new Error('intentional-script-error');
      }),
      { message: 'intentional-script-error' },
    );
  }, true);
});

test('WebDriver instruments only the HTML and relays assets from the selected build', async () => {
  const seen = [];
  const upstream = createServer((req, res) => {
    seen.push(req.url);
    if (req.url === '/build/') res.end('<script type="module">start()</script>');
    else if (req.url === '/build/vimmer.js') res.end('export const test = true;');
    else if (req.url === '/build/vimmer_bg.wasm' && req.headers['accept-encoding']?.includes('gzip')) {
      res.writeHead(200, { 'content-encoding': 'gzip', 'content-type': 'application/wasm' });
      res.end(gzipSync(Buffer.from([0, 97, 115, 109])));
    } else res.writeHead(404).end();
  });
  await new Promise(resolve => upstream.listen(0, '127.0.0.1', resolve));
  const previous = process.env.VIMMER_URL;
  process.env.VIMMER_URL = `http://127.0.0.1:${upstream.address().port}/build/`;
  let origin;
  try {
    await withDriver(async (_page, _requests, { context, output }) => {
      await context.addInitScript(
        function probe(options) {
          window.options = options;
        },
        { gpuTimers: true },
      );
      origin = context.fixtureUrl();
      const html = await (await fetch(origin)).text();
      assert(html.includes(')({"gpuTimers":true});</script>'));
      assert(html.includes('import * as wasm from "./vimmer.js"; window.__vimmerModule = wasm;'));
      assert.equal(html, await readFile(path.join(output, 'firefox-stock-fixture-1', 'index.html'), 'utf8'));
      assert.equal(await (await fetch(new URL('vimmer.js', origin))).text(), 'export const test = true;');
      const wasm = await fetch(new URL('vimmer_bg.wasm', origin));
      assert.equal(wasm.headers.get('content-encoding'), 'gzip');
      assert.deepEqual(Buffer.from(await wasm.arrayBuffer()), Buffer.from([0, 97, 115, 109]));
      assert.equal((await fetch(new URL('unknown', origin))).status, 404);
      assert.deepEqual(seen, ['/build/', '/build/vimmer.js', '/build/vimmer_bg.wasm']);
    }, true);
    await assert.rejects(fetch(origin));
  } finally {
    if (previous === undefined) delete process.env.VIMMER_URL;
    else process.env.VIMMER_URL = previous;
    upstream.closeAllConnections();
    await new Promise(resolve => upstream.close(resolve));
  }
});
