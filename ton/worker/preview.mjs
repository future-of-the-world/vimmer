export async function preview(request, context, { cache, read, render, namespace, matchesId }) {
  const url = new URL(request.url);
  const match = /^\/([0-9a-f]{64})\.webp$/.exec(url.pathname);
  const error = (status, headers) =>
    new Response(null, {
      status,
      headers: { 'Cache-Control': 'no-store', ...headers },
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
      const bytes = await read(value);
      if (bytes && matchesId && !matchesId(bytes, id)) throw Error('Invalid stored drawing');
      if (!bytes) return error(404);
      response = new Response(render(bytes), {
        headers: {
          'Content-Type': 'image/webp',
          'Cache-Control': 'public, max-age=31536000, immutable, no-transform',
          'Access-Control-Allow-Origin': '*',
          'X-Content-Type-Options': 'nosniff',
        },
      });
      context.waitUntil(cache.put(key, response.clone()));
    }
    return request.method === 'HEAD' ? new Response(null, response) : response;
  } catch (errorReason) {
    console.error('[preview]', id, errorReason);
    return error(503, { 'Retry-After': '10' });
  }
}
