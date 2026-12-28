import { Address, Cell, contractAddress } from '@ton/core';
import { Buffer } from 'buffer';
import { validName } from '../protocol/client.mjs';
import { identity } from '../protocol/drawing-item.mjs';
import { canvasBudget } from '../protocol/drawing-validator.mjs';
import { collectionAddress, tonNetwork } from '../protocol/network.mjs';

const initialPage = 30;
const catchUpPage = 250;
const maxPages = 50;
const itemBatch = 50;
export const syncBudget = 45_000;
const zeroHash = '0'.repeat(64);
const hexId = id => id.toString(16).padStart(64,'0');

export function transactionHash(hash) {
  if (typeof hash !== 'string') throw Error('Missing transaction hash');
  if (/^[0-9a-f]{64}$/i.test(hash)) return hash.toLowerCase();
  if (!/^[a-zA-Z0-9+/]{43}=$/.test(hash)) throw Error('Invalid transaction hash');
  return Buffer.from(hash,'base64').toString('hex');
}

// Both indexers must refuse a gap rather than advancing past missing events.
export function verifiedPage({transactions},address,cursor,limit) {
  if (!Array.isArray(transactions) || transactions.length>limit) throw Error('Invalid transaction page');
  let {lt,hash} = cursor;
  const finalized = [];
  for (const tx of transactions) {
    if (tx.emulated || (tx.finality!=null && ![2,'finalized'].includes(tx.finality))) break;
    if (!Address.parse(tx.account).equals(address) || tx.prev_trans_lt!==lt ||
        transactionHash(tx.prev_trans_hash)!==hash || typeof tx.lt!=='string' ||
        !/^\d+$/.test(tx.lt) || BigInt(tx.lt)<=BigInt(lt)) {
      throw Error('Incomplete Collection history');
    }
    lt = tx.lt;
    hash = transactionHash(tx.hash);
    finalized.push(tx);
  }
  return {lt,hash,finalized};
}

// Follow the permanent Collection, not a particular Controller. A filtered
// stream of successes alone cannot tell us when the index skipped a message.
function registrations(tx, collection, ids) {
  if (!Array.isArray(tx.out_msgs)) throw Error('Missing outgoing messages');
  for (const msg of tx.out_msgs) {
    // V3 may supply the opcode as hex or an integer. When absent, check
    // the body itself rather than advancing past an unclassified message.
    if (msg.opcode != null && Number(msg.opcode) !== 0x444f4e49) continue;
    if (!Address.parse(msg.source).equals(collection)) throw Error('Unexpected issuance source');
    const body = Cell.fromBase64(msg.message_content.body).beginParse();
    if (body.remainingBits < 32 || body.loadUint(32) !== 0x444f4e49) {
      if (msg.opcode == null) continue;
      throw Error('Invalid issuance notification');
    }
    body.skip(64);
    const id = body.loadUintBig(256);
    // Issued without registration facts is a refusal, not an NFT.
    if (body.loadMaybeRef()) ids.add(String(id));
    body.endParse();
  }
}

// Either ingestion path can be first. Only the scheduled replay advances
// the history cursor or marks catch-up complete.
async function checkpoint(DB,scope) {
  let cursor = await DB.prepare('SELECT * FROM checkpoint WHERE singleton=1').first();
  if (!cursor) {
    await DB.prepare('INSERT OR IGNORE INTO checkpoint(singleton,collection,lt,hash,ready,generation) VALUES (1,?,?,?,0,0)')
      .bind(scope,'0',zeroHash).run();
    cursor = await DB.prepare('SELECT * FROM checkpoint WHERE singleton=1').first();
  }
  if (cursor.collection !== scope) throw Error('Wrong discovery database');
  return cursor;
}

export function discovery(config, initializer, fetcher = fetch) {
  const network = tonNetwork(config.network);
  const collection = collectionAddress(config.vimmersAddress,network);
  const address = collection.toRawString();
  const scope = network.name+':'+address;
  if (initializer.hash().toString('hex') !== config.mintCode.initializer) throw Error('Wrong initializer');

  async function sync({DB, TONCENTER_API_KEY}) {
    const deadline = Date.now()+syncBudget;
    let next = 0;
    async function read(path,params) {
      if (Math.max(next,Date.now()) >= deadline) return;
      const delay = next-Date.now();
      if (delay > 0) await new Promise(resolve=>setTimeout(resolve,delay));
      const remaining = deadline-Date.now();
      if (remaining <= 0) return;
      next = Date.now() + (TONCENTER_API_KEY ? 110 : 1100);
      const response = await fetcher(network.origin+'/api/v3/'+path+'?'+params,{
        headers:TONCENTER_API_KEY ? {'X-API-Key':TONCENTER_API_KEY} : {},
        redirect:'manual',signal:AbortSignal.timeout(Math.min(12000,remaining)),
      });
      if (!response.ok) throw Error('Discovery '+path+' HTTP '+response.status);
      return response.json();
    }

    // Share RPC pacing across pages. Only a full, finalized page warrants
    // another request; each completed batch survives a later interruption.
    for (let page=0; page<maxPages && Date.now()<deadline; page++) {
      if (!await syncPage(DB,read,page ? catchUpPage : initialPage)) break;
    }
  }

  async function syncPage(DB,read,pageSize) {
    const cursor = await checkpoint(DB,scope);

    const result = await read('transactions',new URLSearchParams({
      account:address,start_lt:String(BigInt(cursor.lt)+1n),sort:'asc',limit:String(pageSize),
    }));
    if (result === undefined) return;
    const {transactions} = result;
    const {lt,hash,finalized} = verifiedPage(result,collection,cursor,pageSize);
    const ids = new Set();
    for (const tx of finalized) registrations(tx,collection,ids);

    if (lt === cursor.lt && (cursor.ready || lt === '0')) return;
    const writes = [], names = new Map();
    // Decimal 256-bit indices share the URL. Bound its size independently
    // of transaction page size and commit only after every chunk verifies.
    const keys = [...ids];
    for (let start=0; start<keys.length; start+=itemBatch) {
      const chunk = keys.slice(start,start+itemBatch);
      const params = new URLSearchParams({collection_address:address,limit:String(chunk.length)});
      for (const id of chunk) params.append('index',id);
      const items = await read('nft/items',params);
      if (items === undefined) return;
      const page = [];
      for (const item of items.nft_items) {
        if (!ids.delete(item.index) || !item.init || !Address.parse(item.collection_address).equals(collection) ||
            !validName(item.content?.name)) throw Error('Invalid indexed NFT');
        const id = BigInt(item.index);
        const data = identity(collection,id);
        if (!contractAddress(0,{code:initializer,data}).equals(Address.parse(item.address))) {
          throw Error('Unexpected indexed Item address');
        }
        page.push({name:item.content.name.toLowerCase(),id:hexId(id)});
      }
      if (!page.length) continue;
      // Compare with what the gallery may already have stored for a mint it
      // confirmed itself. An equal mapping is left alone; a different one is
      // replaced by the indexer's view and invalidates every cached page.
      for (const row of (await DB.prepare(`SELECT name,lower(hex(id)) AS id FROM drawings
        WHERE name IN (${page.map(()=>'?').join(',')})`).bind(...page.map(entry=>entry.name)).all()).results) {
        names.set(row.name,row.id);
      }
      for (const {name,id} of page) {
        const previous = names.get(name);
        if (previous===id) continue;
        if (previous) {
          console.error('[discovery] name conflict',name,previous,'->',id);
          writes.push(DB.prepare('UPDATE drawings SET id=? WHERE name=?').bind(Buffer.from(id,'hex'),name));
        } else {
          writes.push(DB.prepare('INSERT INTO drawings(name,id) VALUES (?,?)').bind(name,Buffer.from(id,'hex')));
        }
        names.set(name,id);
      }
    }
    if (ids.size) throw Error('NFT index has not caught up');
    // Search sees each committed page, including during initial replay.
    // Invalidate cached misses on inserts as well as corrected mappings.
    const changed = Number(writes.length>0);
    // Never rewind a newer checkpoint when scheduled invocations overlap.
    writes.push(DB.prepare(`UPDATE checkpoint SET lt=?,hash=?,ready=?,generation=generation+?
      WHERE singleton=1 AND collection=? AND lt=? AND hash=?`)
      .bind(lt,hash,Number(cursor.ready || transactions.length<pageSize),changed,scope,cursor.lt,cursor.hash));
    await DB.batch(writes);
    return transactions.length === pageSize && transactions.at(-1).lt === lt;
  }

  return {scope,sync};
}

export async function search(request,env,context,scope,cache) {
  const url = new URL(request.url);
  if (url.pathname !== '/api/search') return env.ASSETS.fetch(request);
  if (request.method !== 'GET') return new Response(null,{status:405,headers:{Allow:'GET'}});
  const q = url.searchParams.get('q')?.trim().toLowerCase();
  const after = url.searchParams.get('after')?.toLowerCase();
  const limits = url.searchParams.getAll('limit');
  const limit = Number(limits[0] ?? 50);
  if (!validName(q) || (after != null && (!validName(after) || !after.startsWith(q))) ||
      limits.length > 1 || (limits.length && !/^\d+$/.test(limits[0])) || limit < 1 || limit > 100) {
    return new Response(null,{status:400});
  }
  const key = request.headers.get('CF-Connecting-IP');
  if (!(await env.SEARCH_LIMIT.limit({key:key || 'unknown'})).success) {
    return new Response(null,{status:429,headers:{'Retry-After':'60'}});
  }
  const {DB} = env;
  try {
    // History coverage is a monitoring concern. Before the first write
    // there's no collection-scoped generation to cache against.
    const index = await DB.prepare('SELECT collection,generation FROM checkpoint WHERE singleton=1').first();
    if (index && index.collection!==scope) throw Error('Wrong discovery database');
    let cacheKey;
    if (index) {
      cacheKey = new Request(url.origin+'/api/search?'+new URLSearchParams({scope,q,after:after ?? '',limit,generation:index.generation}));
      const hit = await cache.match(cacheKey).catch(()=>undefined);
      if (hit) return hit;
    }
    // ASCII handles sort below '{'. Literal ranges keep '_' literal and
    // allow a primary-key seek even for a common prefix or a deep page.
    const {results} = await DB.prepare(`SELECT name,lower(hex(id)) AS id FROM drawings
      WHERE name ${after ? '>' : '>='} ? AND name < ? ORDER BY name LIMIT ?`).bind(after || q,q+'{',limit+1).all();
    // Only the Worker can key cached results by the current generation.
    const response = Response.json({rows:results.slice(0,limit),more:results.length>limit},{
      headers:{'Cache-Control':cacheKey ? 'public, max-age=0, s-maxage='+(results.length ? 60 : 15) : 'no-store'},
    });
    if (cacheKey) context.waitUntil(cache.put(cacheKey,response.clone()).catch(()=>{}));
    return response;
  } catch (error) {
    console.error('[search]',error);
    return new Response(null,{status:503,headers:{'Retry-After':'60','Cache-Control':'no-store'}});
  }
}

// PUT /api/drawings/<id>: the gallery offers the bytes of a drawing whose mint
// it has just confirmed, so Find and the preview need neither the indexer nor
// a chain read. The chain decides what is stored: one indexed read must show
// an active Item with the pinned code whose geometry matches the id, and
// those bytes become the record. An existing name mapping is left alone; the
// indexer owns conflicts.
export async function store(request,env,reader,scope) {
  const url = new URL(request.url);
  const match = /^\/api\/drawings\/([0-9a-f]{64})$/.exec(url.pathname);
  if (request.method!=='PUT') return new Response(null,{status:405,headers:{Allow:'PUT'}});
  if (!match) return new Response(null,{status:404});
  if (!(await env.DRAWING_LIMIT.limit({key:request.headers.get('CF-Connecting-IP') || 'unknown'})).success) {
    return new Response(null,{status:429,headers:{'Retry-After':'60'}});
  }
  const id = match[1], key = Buffer.from(id,'hex');
  const offered = new Uint8Array(await request.arrayBuffer());
  if (!offered.length || offered.length>canvasBudget.bytes || !reader.matchesId(offered,id)) {
    return new Response(null,{status:offered.length>canvasBudget.bytes ? 413 : 400});
  }
  const {DB} = env;
  // A preview can have cached the bytes without indexing the name.
  await checkpoint(DB,scope);
  if (await DB.prepare(`SELECT 1 FROM drawing_bytes b WHERE b.id=?
    AND EXISTS (SELECT 1 FROM drawings WHERE id=b.id)`).bind(key).first()) return new Response(null,{status:204});
  let drawing;
  try { drawing = await reader.mintedDrawing(BigInt('0x'+id)); }
  catch (errorReason) {
    console.error('[drawings]',id,errorReason);
    return new Response(null,{status:503,headers:{'Retry-After':'10'}});
  }
  if (!drawing) return new Response(null,{status:404});
  await DB.prepare('INSERT OR IGNORE INTO drawing_bytes VALUES(?,?)').bind(key,Buffer.from(drawing.bytes)).run();
  const named = await DB.prepare(`INSERT INTO drawings(name,id) VALUES(?,?) ON CONFLICT(name) DO NOTHING RETURNING name`)
    .bind(drawing.handle.toLowerCase(),key).all();
  if (named.results.length) {
    await DB.prepare('UPDATE checkpoint SET generation=generation+1 WHERE singleton=1 AND collection=?').bind(scope).run();
  }
  return new Response(null,{status:201,headers:{'Cache-Control':'no-store'}});
}
