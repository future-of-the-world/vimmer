import assert from 'node:assert/strict';
import { test } from 'node:test';
import { assetDigest, verifyPilotAssets } from '../lib/verified-pilot-assets.mjs';

const base = 'http://127.0.0.1:8021/';
const bytes = Buffer.from('deterministic reference bytes');
const expected = { 'index.html': assetDigest(bytes), 'vimmer.js': assetDigest(bytes) };

async function fixture() {
  let handler, matches;
  const frame = {};
  const page = { mainFrame: () => frame, route: async (match, handle) => { matches = match; handler = handle; } };
  const verifier = await verifyPilotAssets(page, base, expected);
  const serve = async (name, opts = {}) => {
    const url = new URL(name, base).href;
    const seen = { delivered: null, aborted: false, disposed: false };
    await handler({
      request: () => ({ url: () => url, method: () => opts.method ?? 'GET', frame: () => frame,
        redirectedFrom: () => null, headers: () => ({ accept: '*/*' }) }),
      async fetch(config) {
        assert.equal(config.maxRedirects, 0);
        assert.equal(config.maxRetries, 0);
        assert.equal(config.headers['accept-encoding'], 'identity');
        return { status: () => opts.status ?? 200, url: () => url, headers: () => opts.headers ?? {},
          body: async () => opts.body ?? bytes, dispose: async () => { seen.disposed = true; } };
      },
      async fulfill({ body }) { seen.delivered = body; },
      async abort() { seen.aborted = true; },
    });
    return seen;
  };
  return { verifier, serve, matches };
}

test('assetDigest accepts fetch array buffers and Playwright buffers', () => {
  const ab = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  assert.equal(assetDigest(ab), assetDigest(bytes));
});

test('pilot routes only exact URLs and records the same bytes it fulfills', async () => {
  const { verifier, serve, matches } = await fixture();
  assert(matches(new URL(base)) && matches(new URL('vimmer.js', base)));
  assert(!matches(new URL('vimmer.js?other', base)) && !matches(new URL('http://127.0.0.1:9/vimmer.js')));
  assert.throws(() => verifier.check(), /Missing verified browser/);
  for (const path of ['', 'vimmer.js']) {
    assert.deepEqual(await serve(path), { delivered: bytes, aborted: false, disposed: true });
  }
  assert.deepEqual(verifier.check(), expected);
  assert.equal((await serve('vimmer.js')).aborted, true);
  assert.throws(() => verifier.check(), /Repeated pilot asset/);
});

test('pilot fails closed on mismatches, unexpected encodings or redirects', async () => {
  for (const [opts, message] of [
    [{ body: Buffer.from('different') }, /differs from the pinned bytes/],
    [{ headers: { 'content-encoding': 'gzip' } }, /identity-encoded/],
    [{ status: 302 }, /Unexpected pilot asset response/],
  ]) {
    const { verifier, serve } = await fixture();
    const seen = await serve('', opts);
    assert.deepEqual(seen, { delivered: null, aborted: true, disposed: true });
    await assert.rejects(verifier.whileLoading(new Promise(() => {})), message);
    assert.throws(() => verifier.check(), message);
  }
});
