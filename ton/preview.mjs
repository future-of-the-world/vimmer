// Cache only verified drawings. The public identity is the SHA-256 of the
// original bytes, independent of the owner, display name and upload time.
const sha256 = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),
  byte => byte.toString(16).padStart(2,'0')).join('');

// `load` reads bytes stored by PUT /api/drawings/<id> or an earlier render;
// `save` stores what `read` returned from the chain. Both are optional.
export async function preview(request, context, { cache, read, render, namespace, load, save }) {
  const url = new URL(request.url);
  const match = /^\/([0-9a-f]{64})\.webp$/.exec(url.pathname);
  const error = (status, headers) => new Response(null, {
    status, headers: { 'Cache-Control': 'no-store', ...headers },
  });
  if (!match) return error(404);
  if (!['GET', 'HEAD'].includes(request.method)) return error(405, { Allow: 'GET, HEAD' });
  const id = match[1];
  const value = BigInt('0x' + id);
  url.search = '';
  url.searchParams.set('collection', namespace);
  const key = new Request(url);
  try {
    let response = await cache.match(key);
    if (!response) {
      // Stored bytes are verified again before use; a missing or damaged
      // row falls back to the chain, which is the only other source.
      const stored = load ? await load(value).catch(() => null) : null;
      let bytes = stored?.length && await sha256(stored) === id ? stored : null;
      if (!bytes) {
        bytes = await read(value);
        if (bytes && save) context.waitUntil(Promise.resolve(save(value, bytes)).catch(() => {}));
      }
      if (!bytes) return error(404);
      response = new Response(render(bytes), { headers: {
        'Content-Type': 'image/webp',
        'Cache-Control': 'public, max-age=31536000, immutable, no-transform',
        'Access-Control-Allow-Origin': '*',
        'X-Content-Type-Options': 'nosniff',
      } });
      context.waitUntil(cache.put(key, response.clone()));
    }
    return request.method === 'HEAD' ? new Response(null, response) : response;
  } catch (errorReason) {
    console.error('[preview]', id, errorReason);
    return error(503, { 'Retry-After': '10' });
  }
}
