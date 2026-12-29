import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';

export async function assetManifest(url) {
  const response = await fetch(new URL('asset-manifest.json', url));
  if (!response.ok || !response.headers.get('content-type')?.includes('application/json')) return {};
  return response.json();
}

async function assetHash(url, name, manifest) {
  const response = await fetch(new URL(manifest[name] || name, url));
  assert(response.ok, `Cannot identify served ${name}`);
  return createHash('sha256')
    .update(Buffer.from(await response.arrayBuffer()))
    .digest('hex');
}
export async function servedBuild(url) {
  return assetHash(url, 'vimmer_bg.wasm', await assetManifest(url));
}
export async function servedAssets(url) {
  const manifest = await assetManifest(url);
  const [wasmSha256, jsSha256] = await Promise.all([
    assetHash(url, 'vimmer_bg.wasm', manifest),
    assetHash(url, 'vimmer.js', manifest),
  ]);
  return { wasmSha256, jsSha256 };
}
export function requireDistinct(reference, candidate) {
  assert.notEqual(reference, candidate, 'Reference and candidate Wasm hashes must differ; refusing a self-comparison');
}
