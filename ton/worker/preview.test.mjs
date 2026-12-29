import test from 'node:test';
import assert from 'node:assert/strict';
import { preview } from './preview.mjs';

const id = '0'.repeat(63) + 'a';
const path = '/' + id + '.webp';
const request = (path, method = 'GET') => new Request('https://preview.vimmer.dev' + path, { method });

test('WebP responses share a cache across query strings and HEAD, but not collections', async () => {
  const entries = new Map();
  const context = { waitUntil() {} };
  let reads = 0;
  const services = {
    namespace: 'testnet:a',
    read(value) {
      reads++;
      assert.equal(value, 10n);
      return Uint8Array.of(1);
    },
    render: bytes => bytes,
    cache: {
      match: key => entries.get(key.url)?.clone(),
      put: (key, value) => entries.set(key.url, value),
    },
  };
  const response = await preview(request(path + '?test'), context, services);
  assert.equal(response.headers.get('Content-Type'), 'image/webp');
  assert.match(response.headers.get('Cache-Control'), /immutable/);
  assert.deepEqual(new Uint8Array(await response.arrayBuffer()), Uint8Array.of(1));
  const head = await preview(request(path, 'HEAD'), context, services);
  assert.equal(head.status, 200);
  assert.equal(head.body, null);
  assert.equal(reads, 1);
  services.namespace = 'testnet:b';
  await preview(request(path), context, services);
  assert.equal(reads, 2);
});

test('invalid requests avoid RPC; unminted drawings are not cached', async () => {
  let reads = 0;
  const services = {
    cache: { match: () => undefined },
    read() {
      reads++;
      return null;
    },
  };
  for (const [url, method, status] of [
    ['/a.webp', 'GET', 404],
    ['/preview' + path, 'GET', 404],
    [path + '/extra', 'GET', 404],
    [path, 'POST', 405],
    [path, 'GET', 404],
  ]) {
    const response = await preview(request(url, method), {}, services);
    assert.equal(response.status, status);
    assert.equal(response.headers.get('Cache-Control'), 'no-store');
  }
  assert.equal(reads, 1);
});

test('corrupted engine bytes are never rendered or cached', async () => {
  const services = {
    cache: { match: () => null },
    read: async () => Uint8Array.of(9),
    matchesId: () => false,
    render: () => assert.fail(),
  };
  const response = await preview(request(path), {}, services);
  assert.equal(response.status, 503);
  assert.equal(response.headers.get('Cache-Control'), 'no-store');
});
