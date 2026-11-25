import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';

async function assetHash(url, name) {
  const response = await fetch(new URL(name, url));
  assert(response.ok, `Cannot identify served ${name}`);
  return createHash('sha256').update(Buffer.from(await response.arrayBuffer())).digest('hex');
}
export function servedBuild(url) { return assetHash(url, 'vimmer_bg.wasm'); }
export async function servedAssets(url) {
  const [wasmSha256, jsSha256] = await Promise.all([
    servedBuild(url), assetHash(url, 'vimmer.js'),
  ]);
  return { wasmSha256, jsSha256 };
}
export function requireDistinct(reference, candidate) {
  assert.notEqual(reference, candidate, 'Reference and candidate Wasm hashes must differ; refusing a self-comparison');
}
