import { Address, Cell, contractAddress } from '@ton/core';
import { Buffer } from 'buffer';
import { validName } from './client.mjs';
import { identity } from './core-item.mjs';
import { collectionAddress, tonNetwork } from './network.mjs';

const initialPage = 30;
const catchUpPage = 250;
const maxPages = 50;
const itemBatch = 50;
export const syncBudget = 45_000;
const zeroHash = '0'.repeat(64);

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
    let cursor = await DB.prepare('SELECT * FROM checkpoint WHERE singleton=1').first();
    if (!cursor) {
      await DB.prepare('INSERT OR IGNORE INTO checkpoint VALUES (1,?,?,?,0)').bind(scope,'0',zeroHash).run();
      cursor = await DB.prepare('SELECT * FROM checkpoint WHERE singleton=1').first();
    }
    if (cursor.collection !== scope) throw Error('Wrong discovery database');

    const result = await read('transactions',new URLSearchParams({
      account:address,start_lt:String(BigInt(cursor.lt)+1n),sort:'asc',limit:String(pageSize),
    }));
    if (result === undefined) return;
    const {transactions} = result;
    const {lt,hash,finalized} = verifiedPage(result,collection,cursor,pageSize);
    const ids = new Set();
    for (const tx of finalized) registrations(tx,collection,ids);

    if (lt === cursor.lt && (cursor.ready || lt === '0')) return;
    const writes = [];
    // Decimal 256-bit indices share the URL. Bound its size independently
    // of transaction page size and commit only after every chunk verifies.
    const keys = [...ids];
    for (let start=0; start<keys.length; start+=itemBatch) {
      const chunk = keys.slice(start,start+itemBatch);
      const params = new URLSearchParams({collection_address:address,limit:String(chunk.length)});
      for (const id of chunk) params.append('index',id);
      const items = await read('nft/items',params);
      if (items === undefined) return;
      const {nft_items} = items;
      for (const item of nft_items) {
        if (!ids.delete(item.index) || !item.init || !Address.parse(item.collection_address).equals(collection) ||
            !validName(item.content?.name)) throw Error('Invalid indexed NFT');
        const id = BigInt(item.index);
        const data = identity(collection,id);
        if (!contractAddress(0,{code:initializer,data}).equals(Address.parse(item.address))) {
          throw Error('Unexpected indexed Item address');
        }
        // Replays are harmless. A conflicting identity fails the NOT NULL
        // constraint and rolls back the entire page, including its cursor.
        writes.push(DB.prepare(`INSERT INTO drawings(name,id) VALUES (?,?)
          ON CONFLICT(name) DO UPDATE SET id=NULL WHERE id<>excluded.id`)
          .bind(item.content.name.toLowerCase(),Buffer.from(id.toString(16).padStart(64,'0'),'hex')));
      }
    }
    if (ids.size) throw Error('NFT index has not caught up');
    // Never rewind a newer checkpoint when scheduled invocations overlap.
    writes.push(DB.prepare(`UPDATE checkpoint SET lt=?,hash=?,ready=?
      WHERE singleton=1 AND collection=? AND lt=? AND hash=?`)
      .bind(lt,hash,Number(cursor.ready || transactions.length<pageSize),scope,cursor.lt,cursor.hash));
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
  const cacheKey = new Request(url.origin+'/api/search?'+new URLSearchParams({scope,q,after:after ?? '',limit}));
  const hit = await cache.match(cacheKey).catch(()=>undefined);
  if (hit) return hit;
  const {DB} = env;
  const ready = await DB.prepare('SELECT ready FROM checkpoint WHERE singleton=1 AND collection=?').bind(scope).first();
  if (!ready?.ready) return new Response(null,{status:503,headers:{'Retry-After':'60'}});
  // ASCII handles sort below '{'. Literal ranges keep '_' literal and
  // allow a primary-key seek even for a common prefix or a deep page.
  const {results} = await DB.prepare(`SELECT name,lower(hex(id)) AS id FROM drawings
    WHERE name ${after ? '>' : '>='} ? AND name < ? ORDER BY name LIMIT ?`).bind(after || q,q+'{',limit+1).all();
  const response = Response.json({rows:results.slice(0,limit),more:results.length>limit},{
    headers:{'Cache-Control':'public, max-age='+(results.length ? 60 : 15)},
  });
  context.waitUntil(cache.put(cacheKey,response.clone()).catch(()=>{}));
  return response;
}
