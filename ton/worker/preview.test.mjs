import test from 'node:test';
import assert from 'node:assert/strict';
import { preview } from './preview.mjs';

const id = '0'.repeat(63) + 'a';
const path = '/' + id + '.webp';
const request = (path, method = 'GET') => new Request('https://preview.vimmers.dev' + path, { method });

test('WebP responses share a cache across query strings and HEAD, but not collections', async () => {
  const entries = new Map();
  const context = { waitUntil() {} };
  let reads = 0;
  const services = {
    namespace: 'testnet:a',
    read(value) { reads++; assert.equal(value, 10n); return Uint8Array.of(1); },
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
  const services = { cache: { match: () => undefined }, read() { reads++; return null; } };
  for (const [url, method, status] of [
    ['/a.webp', 'GET', 404], ['/preview' + path, 'GET', 404], [path + '/extra', 'GET', 404], [path, 'POST', 405],
    [path, 'GET', 404],
  ]) {
    const response = await preview(request(url, method), {}, services);
    assert.equal(response.status, status);
    assert.equal(response.headers.get('Cache-Control'), 'no-store');
  }
  assert.equal(reads, 1);
});

const sha256 = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),
  byte => byte.toString(16).padStart(2,'0')).join('');

test('stored bytes skip the chain read; damaged, missing or failing storage falls back and is written through', async () => {
  const bytes = Uint8Array.of(1, 2, 3), id = await sha256(bytes), value = BigInt('0x' + id), path = '/' + id + '.webp';
  const pending = [];
  const context = { waitUntil(p) { pending.push(p); } };
  const services = (load, save) => ({ cache: { match: () => undefined, put: async () => {} }, namespace: 'testnet:a',
    read: async v => { reads.push(v); return bytes; }, render: b => b, load, save });
  let reads = [], saved = [];
  // A verified row serves the preview; nothing else runs.
  assert.equal((await preview(request(path), context, services(async () => bytes, async (...args) => saved.push(args)))).status, 200);
  assert.deepEqual(reads, []);
  assert.deepEqual(saved, []);
  // A damaged row fails the hash check: the chain is read and the row repaired.
  assert.equal((await preview(request(path), context, services(async () => Uint8Array.of(9), async (...args) => saved.push(args)))).status, 200);
  assert.deepEqual(reads, [value]);
  assert.deepEqual(saved, [[value, bytes]]);
  // Missing or failing storage takes the same fallback.
  for (const load of [async () => null, async () => { throw Error('no database'); }]) {
    reads = []; saved = [];
    assert.equal((await preview(request(path), context, services(load, async (...args) => saved.push(args)))).status, 200);
    assert.deepEqual(reads, [value]);
    assert.deepEqual(saved, [[value, bytes]]);
  }
  await Promise.all(pending);
});
