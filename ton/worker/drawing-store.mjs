// HTTP and D1 bindings for the Rust read interface. No provider is available here.
export const drawingKey = id => typeof id === 'string' && /^[0-9a-f]{64}$/.test(id);

export function database(db) {
  const statement = ([sql, args]) => (args.length ? db.prepare(sql).bind(...args) : db.prepare(sql));
  return {
    query: async args => JSON.stringify((await statement(args).all()).results),
    batch: async args => {
      await db.batch(args.map(statement));
      return '';
    },
  };
}
export function reads({ DB, MONITOR }) {
  return {
    invoke(op, raw) {
      if (op === 'query') return database(DB).query(JSON.parse(raw));
      if (op === 'historyQuery') return database(MONITOR).query(JSON.parse(raw));
      throw Error('Unexpected read operation');
    },
  };
}

export async function smallJson(request) {
  if (!request.headers.get('Content-Type')?.startsWith('application/json') || !request.body) return null;
  const reader = request.body.getReader(),
    buffer = new Uint8Array(2048);
  let size = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (size + value.length > buffer.length) {
      await reader.cancel();
      return null;
    }
    buffer.set(value, size);
    size += value.length;
  }
  try {
    return JSON.parse(new TextDecoder().decode(buffer.subarray(0, size)));
  } catch {
    return null;
  }
}

export async function drawingRequest(request, env, scope, engine) {
  const { pathname, searchParams } = new URL(request.url);
  const route = pathname.slice('/api/'.length);
  if (!['gallery', 'artwork', 'search', 'status'].includes(route)) return new Response(null, { status: 404 });
  const method = route === 'artwork' ? 'POST' : 'GET';
  if (request.method !== method) return new Response(null, { status: 405, headers: { Allow: method } });
  if (route === 'search') {
    if (searchParams.getAll('limit').length > 1) return new Response(null, { status: 400 });
    if (!(await env.SEARCH_LIMIT.limit({ key: request.headers.get('CF-Connecting-IP') || 'unknown' })).success)
      return new Response(null, { status: 429, headers: { 'Retry-After': '60' } });
  }
  const params = method === 'POST' ? await smallJson(request) : Object.fromEntries(searchParams);
  const body = await engine.read_collection(reads(env), scope, route, JSON.stringify(params));
  if (body === '400') return new Response(null, { status: 400 });
  if (body === 'null')
    return new Response(null, { status: 503, headers: { 'Retry-After': '5', 'Cache-Control': 'no-store' } });
  const headers = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' };
  if (route === 'status') {
    const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(body));
    headers.ETag = '"' + Buffer.from(digest).toString('hex') + '"';
    if (request.headers.get('if-none-match') === headers.ETag) return new Response(null, { status: 304, headers });
  }
  return new Response(body, { headers });
}
