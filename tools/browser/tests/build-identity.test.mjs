import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { servedBuild, servedAssets, requireDistinct } from '../lib/build-identity.mjs';

test('two URLs serving the same build cannot establish image equivalence', async () => {
  const server = createServer((request, response) =>
    response.end(request.url.startsWith('/different/') ? 'candidate' : 'reference'),
  );
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const base = `http://127.0.0.1:${server.address().port}/`;
  try {
    const reference = await servedBuild(base);
    const sameUrl = await servedBuild(base);
    const alias = await servedBuild(base + 'alias/');
    assert.throws(() => requireDistinct(reference, sameUrl), /hashes must differ/);
    assert.throws(() => requireDistinct(reference, alias), /hashes must differ/);
    requireDistinct(reference, await servedBuild(base + 'different/'));
  } finally {
    await new Promise(resolve => server.close(resolve));
  }
});

test('same Wasm with different JavaScript is not the same fixture', async () => {
  const server = createServer((request, response) =>
    response.end(request.url.endsWith('.wasm') ? 'same-wasm' : request.url.startsWith('/alias/') ? 'other-js' : 'js'),
  );
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const base = `http://127.0.0.1:${server.address().port}/`;
  try {
    const original = await servedAssets(base);
    const alias = await servedAssets(base + 'alias/');
    assert.equal(original.wasmSha256, alias.wasmSha256);
    assert.notDeepEqual(original, alias);
  } finally {
    await new Promise(resolve => server.close(resolve));
  }
});
