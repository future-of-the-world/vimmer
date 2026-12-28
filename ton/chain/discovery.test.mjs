import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { Address, beginCell, contractAddress } from '@ton/core';
import { discovery, search, store } from './discovery.mjs';
import { identity } from '../protocol/drawing-item.mjs';
import { canvasBudget } from '../protocol/drawing-validator.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { createReader } from './vimmers-reader.mjs';
import { code } from '../cli/testnet.mjs';

const initializer = await code('mint/initializer');
const collection = new Address(0,Buffer.alloc(32,1));
const config = {network:'testnet',vimmersAddress:collection.toRawString(),
  mintCode:{initializer:initializer.hash().toString('hex')}};

// Exercise the real schema and atomic D1 batch boundary without a cloud account.
function database(t) {
  const db = new DatabaseSync(':memory:');
  t.after(()=>db.close());
  db.exec(readFileSync(new URL('./discovery.sql', import.meta.url),'utf8'));
  return {
    prepare(sql) {
      const stmt = db.prepare(sql);
      let args = [];
      return {
        bind(...values) { args = values; return this; },
        first:()=>stmt.get(...args),
        all:()=>({results:stmt.all(...args)}),
        run:()=>stmt.run(...args),
      };
    },
    batch(statements) {
      db.exec('BEGIN');
      try {
        statements.forEach(s=>s.run());
        db.exec('COMMIT');
      } catch (error) {
        db.exec('ROLLBACK');
        throw error;
      }
    },
  };
}

const lt = n => n ? String(9007199254740992n+BigInt(n)) : '0';
const hash = n => Buffer.alloc(32,n).toString('base64');
function transaction(n,id,accepted=true) {
  const body = beginCell().storeUint(0x444f4e49,32).storeUint(n,64).storeUint(id,256)
    .storeMaybeRef(accepted ? beginCell().storeUint(1,1).endCell() : null).endCell();
  return {account:config.vimmersAddress,lt:lt(n),hash:hash(n),prev_trans_lt:lt(n-1),
    prev_trans_hash:hash(n-1),finality:2,out_msgs:[{source:config.vimmersAddress,
      opcode:'0x444f4e49',message_content:{body:body.toBoc().toString('base64')}}]};
}
function item(id,name) {
  return {init:true,collection_address:config.vimmersAddress,index:String(id),content:{name},
    address:contractAddress(0,{code:initializer,data:identity(collection,id)}).toString()};
}

test('discovery retries gaps, delays and atomic failures; refusals and replays add no names',async t=>{
  const DB = database(t);
  const transactions = [transaction(1,1),transaction(3,3)];
  let items = [item(1,'Cat')];
  let fail = false;
  const {sync} = discovery(config,initializer,async(url,options)=>{
    const u = new URL(url);
    assert.equal(u.origin,'https://testnet.toncenter.com');
    assert.equal(options.headers['X-API-Key'],'local');
    if (fail) return new Response(null,{status:429});
    if (u.pathname.endsWith('/transactions')) {
      assert.equal(u.searchParams.get('sort'),'asc');
      assert.equal(u.searchParams.get('account'),config.vimmersAddress);
      const from = BigInt(u.searchParams.get('start_lt'));
      return Response.json({transactions:transactions.filter(tx=>BigInt(tx.lt)>=from)});
    }
    assert.equal(u.pathname,'/api/v3/nft/items');
    const ids = u.searchParams.getAll('index');
    assert(!ids.includes('2'));
    return Response.json({nft_items:items.filter(i=>ids.includes(i.index))});
  });
  const poll = ()=>sync({DB,TONCENTER_API_KEY:'local'});
  const position = ()=>DB.prepare('SELECT * FROM checkpoint').first().lt;
  const names = ()=>DB.prepare('SELECT name FROM drawings ORDER BY name').all().results.map(r=>r.name);
  await assert.rejects(poll(),/Incomplete/);
  transactions.splice(1,0,transaction(2,2,false));
  transactions[1].prev_trans_hash = hash(8);
  await assert.rejects(poll(),/Incomplete/);
  transactions[1].prev_trans_hash = hash(1);
  await assert.rejects(poll(),/not caught up/);
  items.push(item(3,'Catfish'));
  items[1].address = items[0].address;
  await assert.rejects(poll(),/address/);
  assert.deepEqual(names(),[]);
  assert.equal(position(),'0');
  items = [item(3,'Catfish'),item(1,'Cat')];
  await poll();
  assert.equal(position(),lt(3));
  assert.deepEqual(names(),['cat','catfish']);
  fail = true;
  await assert.rejects(poll(),/429/);
  fail = false;
  transactions.push(transaction(4,1),transaction(5,5));
  transactions[4].finality = 1;
  await poll();
  assert.equal(position(),lt(4));
  assert.deepEqual(names(),['cat','catfish']);
  transactions[4].finality = 2;
  delete transactions[4].out_msgs[0].opcode;
  items.push(item(5,'Dog'));
  await poll();
  assert.deepEqual(names(),['cat','catfish','dog']);
  const other = discovery({...config,network:'mainnet'},initializer);
  await assert.rejects(other.sync({DB}),/Wrong discovery database/);
});

test('catch-up chunks metadata and resumes at the last complete page after a delay',async t=>{
  const DB = database(t);
  const transactions = Array.from({length:280},(_,i)=>transaction(i+1,i+1));
  const calls = [];
  let delayed = true;
  const {sync} = discovery(config,initializer,async url=>{
    const {pathname,searchParams:p} = new URL(url);
    const limit = Number(p.get('limit'));
    if (pathname.endsWith('/transactions')) {
      const start = BigInt(p.get('start_lt'));
      calls.push([start,limit]);
      return Response.json({transactions:transactions.filter(tx=>BigInt(tx.lt)>=start).slice(0,limit)});
    }
    const ids = p.getAll('index');
    assert.equal(ids.length,limit);
    calls.push(limit);
    if (delayed && ids.includes('280')) ids.pop();
    return Response.json({nft_items:ids.map(i=>item(BigInt(i),'Art_'+i))});
  });
  const poll = ()=>sync({DB,TONCENTER_API_KEY:'local'});
  const position = ()=>DB.prepare('SELECT lt,ready,(SELECT count(*) FROM drawings) AS n FROM checkpoint').first();
  const {find} = searchClient(DB,scope);
  await assert.rejects(poll(),/not caught up/);
  assert.deepEqual(calls,[[1n,30],30,[BigInt(lt(31)),250],50,50,50,50,50]);
  assert.deepEqual({...position()},{lt:lt(30),ready:0,n:30});
  assert.equal((await (await find('art_30')).json()).rows[0].name,'art_30');
  assert.deepEqual(await (await find('art_280')).json(),{rows:[],more:false});
  calls.length = 0;
  delayed = false;
  await poll();
  assert.deepEqual(calls,[[BigInt(lt(31)),30],30,[BigInt(lt(61)),250],50,50,50,50,20]);
  assert.deepEqual({...position()},{lt:lt(280),ready:1,n:280});
  assert.equal((await (await find('art_280')).json()).rows[0].name,'art_280');
});

test('catch-up stops at a pending tail, deadline or 50 pages, even with more history',async t=>{
  const DB = database(t);
  let clock = 0, calls = 0, pending = true;
  t.mock.method(Date,'now',()=>clock);
  const {sync} = discovery(config,initializer,async url=>{
    const p = new URL(url).searchParams;
    const start = BigInt(p.get('start_lt'));
    const first = start===1n ? 1 : Number(start-9007199254740992n);
    const transactions = Array.from({length:Number(p.get('limit'))},(_,i)=>{
      const n = first+i;
      return {account:config.vimmersAddress,lt:lt(n),hash:hash(n),prev_trans_lt:lt(n-1),
        prev_trans_hash:hash(n-1),out_msgs:[]};
    });
    if (pending) transactions.at(-1).finality = 1;
    clock += ++calls===2 ? 45000 : 200;
    return Response.json({transactions});
  });
  const poll = ()=>sync({DB,TONCENTER_API_KEY:'local'});
  const position = ()=>DB.prepare('SELECT lt FROM checkpoint').first().lt;
  await poll();
  assert.equal(calls,1);
  assert.equal(position(),lt(29));
  pending = false;
  await poll();
  assert.equal(calls,2);
  assert.equal(position(),lt(59));
  await poll();
  assert.equal(calls,52);
  assert.equal(position(),lt(59+30+49*250));
});

function searchClient(DB,defaultScope) {
  const cache = new Map(), pending = [];
  const edge = {match:async k=>cache.get(k.url)?.clone(),put:async(k,v)=>cache.set(k.url,v)};
  const env = {DB,SEARCH_LIMIT:{limit:({key})=>({success:key==='client'})}};
  const find = (q,ip='client',scope=defaultScope)=>search(new Request('https://vimmer.dev/api/search?q='+q,
    {headers:{'CF-Connecting-IP':ip}}),env,{waitUntil:p=>pending.push(p)},scope,edge);
  return {find,cache,pending};
}

test('search validates, limits, normalizes cache keys and pages literal prefixes with exact first',async t=>{
  const DB = database(t);
  const {find,cache,pending} = searchClient(DB,'test');
  for (const q of ['', 'a'.repeat(65),'cat%25','cat&after=dog']) assert.equal((await find(q)).status,400);
  for (const limit of ['', '0','-1','101','1.5','1e1','abc','2&limit=3']) {
    assert.equal((await find('cat&limit='+limit)).status,400);
  }
  const empty = await find('Cat');
  assert.equal(empty.status,200);
  assert.deepEqual(await empty.json(),{rows:[],more:false});
  assert.equal(cache.size,0);
  DB.prepare("INSERT INTO checkpoint VALUES(1,'test','0','',1,0)").run();
  for (const name of ['cat','cat_','cat_1',...Array.from({length:60},(_,i)=>'cat'+i)]) {
    DB.prepare('INSERT INTO drawings VALUES(?,randomblob(32))').bind(name).run();
  }
  const first = await find('CAT');
  assert.match(first.headers.get('Cache-Control'),/max-age=0, s-maxage=60/);
  const {rows,more} = await first.json();
  assert(more);
  assert.equal(rows.length,50);
  assert.equal(rows[0].name,'cat');
  assert.match(rows[0].id,/^[a-f0-9]{64}$/);
  await Promise.all(pending);
  const one = await (await find('cat&limit=1')).json();
  assert.deepEqual(one,{rows:rows.slice(0,1),more:true});
  const three = await (await find('cat&limit=3&after='+one.rows[0].name)).json();
  assert.deepEqual(three,{rows:rows.slice(1,4),more:true});
  assert.equal((await find('cat','limited')).status,429);
  t.mock.method(console,'error',()=>{});
  assert.equal((await find('cat','client','other')).status,503);
  const next = await (await find('cat&after='+rows.at(-1).name)).json();
  assert(!next.more);
  assert.deepEqual(await (await find('cat&limit=13&after='+rows.at(-1).name)).json(),next);
  assert.equal(new Set([...rows,...next.rows].map(r=>r.name)).size,63);
  assert.deepEqual((await (await find('cat_')).json()).rows.map(r=>r.name),['cat_','cat_1']);
  assert.match((await find('unknown')).headers.get('Cache-Control'),/s-maxage=15/);
  for (let i=0;i<101;i++) DB.prepare('INSERT INTO drawings VALUES(?,randomblob(32))').bind('dog'+i).run();
  const hundred = await (await find('dog&limit=100')).json();
  assert.equal(hundred.rows.length,100);
  assert(hundred.more);
  DB.prepare('DELETE FROM drawings').run();
  assert.deepEqual((await (await find('cat')).json()).rows,rows);
  assert.deepEqual((await (await find('cat&limit=50')).json()).rows,rows);
  // Cached pages are keyed by generation; a bump leaves the old pages to expire.
  assert([...cache.keys()].every(k=>k.includes('generation=0')));
  DB.prepare('UPDATE checkpoint SET generation=1').run();
  await find('cat');
  assert([...cache.keys()].some(k=>k.includes('generation=1')));
});

const hex = buffer => buffer.toString('hex');
const digest = data => Buffer.from(canvasEngine().drawing_id(data)).toString('hex');
const picture = n => Buffer.concat([Buffer.from('564d4101e0','hex'),Buffer.alloc(n)]);
const scope = 'testnet:'+config.vimmersAddress;
const checkpoint = (DB,ready=0) => DB.prepare(`INSERT OR IGNORE INTO checkpoint(singleton,collection,lt,hash,ready,generation)
  VALUES (1,?,'0','${'0'.repeat(64)}',?,0)`).bind(scope,ready).run();
const mapping = (DB,name) => DB.prepare('SELECT lower(hex(id)) AS id FROM drawings WHERE name=?').bind(name).first()?.id;
const generation = DB => DB.prepare('SELECT generation FROM checkpoint').first().generation;

test('search returns 503 for a database outage, not an empty result',async t=>{
  t.mock.method(console,'error',()=>{});
  const DB = database(t);
  DB.prepare('DROP TABLE drawings').run();
  const response = await searchClient(DB,scope).find('cat');
  assert.equal(response.status,503);
  assert.equal(response.headers.get('Cache-Control'),'no-store');
});

test('direct mints are searchable before replay starts and during a history outage',async t=>{
  const DB = database(t);
  const {find} = searchClient(DB,scope);
  const reader = createReader(config,{drawingId:canvasEngine().drawing_id});
  const env = {DB,DRAWING_LIMIT:{limit:()=>({success:true})}};
  const put = async (n,handle)=>{
    const bytes = picture(n), id = digest(bytes);
    reader.mintedDrawing = async ()=>({handle,bytes});
    const response = await store(new Request('https://vimmer.dev/api/drawings/'+id,{method:'PUT',body:bytes}),env,reader,scope);
    assert.equal(response.status,201);
    return {name:handle.toLowerCase(),id};
  };
  const cat = await put(0,'Cat');
  assert.deepEqual(await (await find('cat')).json(),{rows:[cat],more:false});
  const {sync} = discovery(config,initializer,async()=>new Response(null,{status:500}));
  await assert.rejects(sync(env),/transactions HTTP 500/);
  assert.deepEqual(await (await find('cat')).json(),{rows:[cat],more:false});
  // Even if a preview already stored the bytes, a confirmed mint adds
  // its name and invalidates the previously cached prefix.
  DB.prepare('INSERT INTO drawing_bytes VALUES(?,?)').bind(Buffer.from(digest(picture(1)),'hex'),picture(1)).run();
  const fish = await put(1,'Catfish');
  assert.deepEqual(await (await find('cat')).json(),{rows:[cat,fish],more:false});
  assert.deepEqual({...DB.prepare('SELECT collection,lt,ready FROM checkpoint').first()},
    {collection:scope,lt:'0',ready:0});
});

test('PUT stores chain-verified bytes and a new name, skips existing mappings and never trusts the offer',async t=>{
  const DB = database(t);
  checkpoint(DB,1);
  const id = digest(picture(0));
  let reads = 0;
  const reader = createReader(config,{drawingId:canvasEngine().drawing_id});
  reader.mintedDrawing = async value => {
    reads++;
    assert.equal(value.toString(16).padStart(64,'0'),id);
    return {handle:'Symbol',bytes:Uint8Array.of(9)};
  };
  const env = {DB,DRAWING_LIMIT:{limit:({key})=>({success:key==='client'})}};
  const put = (body,path='/api/drawings/'+id,ip='client',method='PUT') => store(new Request('https://vimmer.dev'+path,
    {method,headers:{'CF-Connecting-IP':ip},body}),env,reader,scope);
  assert.equal((await put(Uint8Array.of(1),undefined,'client','POST')).status,405);
  assert.equal((await put(Uint8Array.of(1),'/api/drawings/abc')).status,404);
  assert.equal((await put(Uint8Array.of(1),undefined,'limited')).status,429);
  assert.equal((await put(Uint8Array.of(1))).status,400);
  assert.equal((await put(new Uint8Array(canvasBudget.bytes+1))).status,413);
  assert.equal(reads,0);
  // The chain's bytes, not the offer, become the record.
  assert.equal((await put(picture(0))).status,201);
  assert.equal(reads,1);
  const stored = DB.prepare('SELECT bytes FROM drawing_bytes WHERE id=?').bind(Buffer.from(id,'hex')).first();
  assert.deepEqual(Buffer.from(stored.bytes),Buffer.from(Uint8Array.of(9)));
  assert.equal(mapping(DB,'symbol'),id);
  assert.equal(generation(DB),1);
  // A repeated offer needs no chain read.
  assert.equal((await put(picture(0))).status,204);
  assert.equal(reads,1);
  // An existing name mapping is the indexer's to resolve: bytes are stored, the name stays.
  const other = digest(picture(7));
  reader.mintedDrawing = async () => ({handle:'SYMBOL',bytes:picture(7)});
  assert.equal((await put(picture(7),'/api/drawings/'+other)).status,201);
  assert.equal(DB.prepare('SELECT count(*) AS n FROM drawing_bytes').first().n,2);
  assert.equal(mapping(DB,'symbol'),id);
  assert.equal(generation(DB),1);
  // An unminted offer and a chain outage are different answers.
  const missing = digest(picture(5));
  reader.mintedDrawing = async () => null;
  assert.equal((await put(picture(5),'/api/drawings/'+missing)).status,404);
  reader.mintedDrawing = async () => { throw Error('index down'); };
  assert.equal((await put(picture(5),'/api/drawings/'+missing)).status,503);
  assert.equal(DB.prepare('SELECT count(*) AS n FROM drawing_bytes').first().n,2);
});

test('indexer skips equal mappings, lets TON Center replace conflicting ones and invalidates cached pages',async t=>{
  const DB = database(t);
  checkpoint(DB);
  const one = Buffer.from('0'.repeat(63)+'1','hex'), two = Buffer.from('0'.repeat(63)+'2','hex');
  // The gallery stored this mapping when it confirmed the mint.
  DB.prepare('INSERT INTO drawings VALUES(?,?)').bind('cat',one).run();
  const transactions = [transaction(1,1)];
  let items = [item(1,'Cat')];
  const {sync} = discovery(config,initializer,async url=>{
    const u = new URL(url);
    if (u.pathname.endsWith('/transactions')) {
      const from = BigInt(u.searchParams.get('start_lt'));
      return Response.json({transactions:transactions.filter(tx=>BigInt(tx.lt)>=from)});
    }
    const ids = u.searchParams.getAll('index');
    return Response.json({nft_items:items.filter(i=>ids.includes(i.index))});
  });
  const poll = ()=>sync({DB,TONCENTER_API_KEY:'local'});
  await poll();
  assert.equal(mapping(DB,'cat'),hex(one));
  assert.equal(generation(DB),0);
  // TON Center later reports the name for another drawing: it wins and cached pages expire.
  const logged = t.mock.method(console,'error',()=>{});
  transactions.push(transaction(2,2));
  items.push(item(2,'CAT'));
  await poll();
  assert.equal(mapping(DB,'cat'),hex(two));
  assert.equal(generation(DB),1);
  assert.equal(logged.mock.callCount(),1);
  // Replaying the same registration is equal again.
  transactions.push(transaction(3,2));
  await poll();
  assert.equal(generation(DB),1);
  assert.equal(logged.mock.callCount(),1);
});
