// For admission pilots only. Capture and verify the exact bytes delivered to
// this page without retrieving bodies from Chromium's inspector cache later.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';

export const assetDigest = bytes => createHash('sha256').update(Buffer.from(bytes)).digest('hex');

export async function verifyPilotAssets(page, base, expected) {
  const assets = new Map(Object.entries(expected).map(([name, sha256]) =>
    [new URL(name === 'index.html' ? '' : name, base).href, { name, sha256 }]));
  const loaded = {};
  const seen = new Set();
  let failure, rejectRequest;
  const rejected = new Promise((_, reject) => { rejectRequest = reject; });
  // A late route failure also remains available to check() at final admission.
  rejected.catch(() => {});
  await page.route(url => assets.has(url.href), async route => {
    const request = route.request();
    const url = request.url();
    const { name, sha256 } = assets.get(url);
    try {
      assert(!seen.has(url), `Repeated pilot asset request: ${name}`);
      seen.add(url);
      assert(request.method() === 'GET' && !request.redirectedFrom() && request.frame() === page.mainFrame(),
        `Expected a direct main-frame asset request: ${name}`);
      const response = await route.fetch({ maxRedirects: 0, maxRetries: 0, timeout: 15_000,
        headers: { ...request.headers(), 'accept-encoding': 'identity' } });
      try {
        assert(response.status() === 200 && response.url() === url, `Unexpected pilot asset response: ${name}`);
        const encoding = response.headers()['content-encoding'];
        assert(encoding === undefined || encoding === 'identity', `Expected an identity-encoded pilot asset: ${name}`);
        const bytes = await response.body();
        const digest = assetDigest(bytes);
        assert.equal(digest, sha256, `Browser asset response differs from the pinned bytes: ${name}`);
        await route.fulfill({ response, body: bytes });
        loaded[name] = digest;
      } finally {
        await response.dispose();
      }
    } catch (error) {
      if (!failure) { failure = error; rejectRequest(error); }
      await route.abort().catch(() => {});
    }
  });
  return {
    whileLoading: promise => Promise.race([promise, rejected]),
    check() {
      if (failure) throw failure;
      assert.deepEqual(loaded, expected, 'Missing verified browser asset delivery');
      return { ...loaded };
    },
  };
}
