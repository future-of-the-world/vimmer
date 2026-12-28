import { validName } from '../protocol/client.mjs';

export const drawingKey=id=>typeof id==='string' && /^[0-9a-f]{64}$/.test(id);
const metadata='id,name AS handle,lower(name) AS name,address,owner';
const invalid=()=>new Response(null,{status:400});
const response=data=>Response.json(data,{headers:{'Cache-Control':'no-store'}});

export async function smallJson(request) {
  if (!request.headers.get('Content-Type')?.startsWith('application/json') || !request.body) return null;
  const reader=request.body.getReader(),buffer=new Uint8Array(2048);
  let size=0;
  while (true) {
    const {done,value}=await reader.read();
    if (done) break;
    if (size+value.length>buffer.length) {await reader.cancel();return null;}
    buffer.set(value,size);
    size+=value.length;
  }
  try {return JSON.parse(new TextDecoder().decode(buffer.subarray(0,size)));}
  catch {return null;}
}

export async function artwork(db,scope,ids) {
  const placeholders=ids.map(()=>'?').join(',');
  const {results}=await db.prepare(`SELECT a.id,a.encoded FROM artwork a JOIN registered_items i ON i.id=a.id
    WHERE a.id IN (${placeholders}) AND i.owner IS NOT NULL AND EXISTS
    (SELECT 1 FROM collection_sync WHERE collection=?)`).bind(...ids,scope).all();
  return Object.fromEntries(results.map(row=>[row.id,row.encoded]));
}

export async function drawingRequest(request,env,scope) {
  const {pathname,searchParams:p}=new URL(request.url);
  const db=env.DB;
  if (pathname==='/api/artwork') {
    if (request.method!=='POST') return new Response(null,{status:405});
    const ids=await smallJson(request);
    if (!Array.isArray(ids) || !ids.length || ids.length>25 || !ids.every(drawingKey)) return invalid();
    return response(await artwork(db,scope,ids));
  }
  if (request.method!=='GET') return new Response(null,{status:405});
  const owner=p.get('owner'),id=p.get('id'),offset=p.get('offset')??'0';
  let sql,args,limit=100;
  if (pathname==='/api/search') {
    const prefix=p.get('q')?.trim().toLowerCase(),after=p.get('after')?.toLowerCase();
    const value=p.get('limit')??'50';
    limit=Number(value);
    if (!validName(prefix) || (after!=null && (!validName(after)||!after.startsWith(prefix))) ||
        p.getAll('limit').length>1 || !/^\d+$/.test(value) || limit<1 || limit>100) return invalid();
    if (!(await env.SEARCH_LIMIT.limit({key:request.headers.get('CF-Connecting-IP')||'unknown'})).success)
      return new Response(null,{status:429,headers:{'Retry-After':'60'}});
    // Literal ranges: '_' is a handle character, never a wildcard.
    sql=`name ${after?'>':'>='} ? AND name < ? ORDER BY registered_items.name LIMIT ?`;
    args=[after||prefix,prefix+'{',limit+1];
  } else if (pathname==='/api/gallery') {
    if (id!=null && !drawingKey(id) || owner!=null && !/^-?\d:[a-f0-9]{64}$/.test(owner) ||
        !/^\d{1,9}$/.test(offset)) return invalid();
    sql=(id?'id=?':owner?'owner=?':'1')+' ORDER BY registered_lt DESC,id LIMIT ? OFFSET ?';
    args=[...(id||owner?[id||owner]:[]),limit+1,Number(offset)];
  } else return new Response(null,{status:404});
  const checkpoint=await db.prepare('SELECT collection FROM collection_sync WHERE singleton=1').first();
  if (checkpoint?.collection!==scope) throw Error('Collection unavailable');
  const {results}=await db.prepare(`SELECT ${metadata} FROM registered_items WHERE owner IS NOT NULL AND ${sql}`).bind(...args).all();
  return response({rows:results.slice(0,limit),more:results.length>limit});
}
