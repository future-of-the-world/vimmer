// A read is never a scheduling signal. Serve the last committed observation
// even when historical rollups are unavailable or the engine is offline.
export async function status(request,{DB,MONITOR},scope) {
  if (request.method!=='GET') return new Response(null,{status:405,headers:{Allow:'GET'}});
  const collection=scope.replace(/^engine:/,'');
  const row=await DB.prepare(`SELECT s.observed,s.seqno,s.reference,s.data,
    c.lt=c.head_lt AND c.hash=c.head_hash AND NOT EXISTS
      (SELECT 1 FROM registered_items WHERE owner IS NULL) AS ready,
    (SELECT count(*) FROM registered_items) AS registered
    FROM live_status s JOIN collection_sync c ON c.collection=s.collection
    WHERE s.singleton=1 AND s.collection=?`).bind(collection).first();
  if (!row) return new Response(null,{status:503,headers:{'Retry-After':'5','Cache-Control':'no-store'}});
  const [network,...address]=collection.split(':');
  const result={network,collection:address.join(':'),observed:row.observed,seqno:row.seqno,
    reference:row.reference,snapshot:JSON.parse(row.data),registered:row.registered,
    discovery:row.ready?'caught up at snapshot':'catching up'};
  try {
    const history=await MONITOR.prepare('SELECT state FROM activity WHERE scope=? AND revision>0').bind(scope).first();
    if (history) {
      const {complete,published}=JSON.parse(history.state);
      if (published) result.activity={...published,complete:complete && published.through>=row.reference};
    }
  } catch (error) {
    console.warn('[status] activity history unavailable',error.message);
  }
  const body=JSON.stringify(result);
  const digest=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(body));
  const etag='"'+Array.from(new Uint8Array(digest),n=>n.toString(16).padStart(2,'0')).join('')+'"';
  const headers={'Content-Type':'application/json','Cache-Control':'no-store',ETag:etag};
  if (etag===request.headers.get('if-none-match')) return new Response(null,{status:304,headers});
  return new Response(body,{headers});
}
