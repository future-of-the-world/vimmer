async function report({MONITOR,DB},scope) {
  const snapshot = await MONITOR.prepare(`SELECT observed,seqno,data FROM snapshots
    WHERE scope=? ORDER BY scheduled DESC LIMIT 1`).bind(scope).first();
  if (!snapshot) return;
  const {observed,seqno} = snapshot;
  const data = JSON.parse(snapshot.data);
  const [network,...address] = scope.replace(/^engine:/,'').split(':');
  const result = {network,collection:address.join(':'),observed,seqno,snapshot:data,discovery:'unavailable'};
  try {
    const index = await DB.prepare('SELECT lt=head_lt AND hash=head_hash AND NOT EXISTS(SELECT 1 FROM registered_items WHERE owner IS NULL) AS ready,lt FROM collection_sync WHERE singleton=1 AND collection=?').bind(network+':'+address.join(':')).first();
    const head = data.health.collection.lastTransactionLt;
    if (head!=null) result.discovery = index?.ready && BigInt(index.lt)>=BigInt(head) ? 'caught up at snapshot' : 'catching up';
  } catch (error) {
    console.warn('[status] discovery checkpoint unavailable',error.message);
  }

  // The cursor may be mid-replay. Serve only its last complete publication.
  const row = await MONITOR.prepare('SELECT state FROM activity WHERE scope=? AND revision>0').bind(scope).first();
  if (row) {
    const {complete,published} = JSON.parse(row.state);
    result.activity = {...published,complete:complete && published.through>=observed};
  }
  return result;
}

export async function status(request,env,context,scope,cache) {
  if (request.method!=='GET') return new Response(null,{status:405,headers:{Allow:'GET'}});
  const key = new URL('/api/status',request.url);
  key.searchParams.set('scope',scope);
  let response = await cache.match(key.href).catch(()=>undefined);
  if (!response) {
    const data = await report(env,scope);
    if (!data) return new Response(null,{status:503,headers:{'Retry-After':'60'}});
    const body = JSON.stringify(data);
    const digest = await crypto.subtle.digest('SHA-256',new TextEncoder().encode(body));
    const etag = '"'+Array.from(new Uint8Array(digest),n=>n.toString(16).padStart(2,'0')).join('')+'"';
    response = new Response(body,{headers:{'Content-Type':'application/json','Cache-Control':'public, max-age=60',ETag:etag}});
    context.waitUntil(cache.put(key.href,response.clone()).catch(()=>{}));
  }
  if (response.headers.get('etag')===request.headers.get('if-none-match')) {
    return new Response(null,{status:304,headers:{ETag:response.headers.get('etag')}});
  }
  return response;
}
