import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { Address, beginCell, contractAddress } from '@ton/core';
import { discovery, search } from './discovery.mjs';
import { identity } from './core-item.mjs';
import { code } from './testnet.mjs';

const initializer = await code('core/initializer');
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
  items[1] = item(3,'CAT');
  await assert.rejects(poll(),/NOT NULL/);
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

test('search validates, limits, normalizes cache keys and pages literal prefixes with exact first',async t=>{
  const DB = database(t);
  const cache = new Map(), pending = [];
  const edge = {match:async k=>cache.get(k.url)?.clone(),put:async(k,v)=>cache.set(k.url,v)};
  const env = {DB,SEARCH_LIMIT:{limit:({key})=>({success:key==='client'})}};
  const find = (q,ip='client',scope='test')=>search(new Request('https://vimmers.dev/api/search?q='+q,
    {headers:{'CF-Connecting-IP':ip}}),env,{waitUntil:p=>pending.push(p)},scope,edge);
  for (const q of ['', 'a'.repeat(65),'cat%25','cat&after=dog']) assert.equal((await find(q)).status,400);
  for (const limit of ['', '0','-1','51','1.5','1e1','abc','2&limit=3']) {
    assert.equal((await find('cat&limit='+limit)).status,400);
  }
  assert.equal((await find('Cat')).status,503);
  DB.prepare("INSERT INTO checkpoint VALUES(1,'test','0','',1)").run();
  for (const name of ['cat','cat_','cat_1',...Array.from({length:60},(_,i)=>'cat'+i)]) {
    DB.prepare('INSERT INTO drawings VALUES(?,randomblob(32))').bind(name).run();
  }
  const first = await find('CAT');
  assert.match(first.headers.get('Cache-Control'),/max-age=60/);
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
  assert.equal((await find('cat','client','other')).status,503);
  const next = await (await find('cat&after='+rows.at(-1).name)).json();
  assert(!next.more);
  assert.deepEqual(await (await find('cat&limit=13&after='+rows.at(-1).name)).json(),next);
  assert.equal(new Set([...rows,...next.rows].map(r=>r.name)).size,63);
  assert.deepEqual((await (await find('cat_')).json()).rows.map(r=>r.name),['cat_','cat_1']);
  assert.match((await find('unknown')).headers.get('Cache-Control'),/max-age=15/);
  DB.prepare('DELETE FROM drawings').run();
  assert.deepEqual((await (await find('cat')).json()).rows,rows);
  assert.deepEqual((await (await find('cat&limit=50')).json()).rows,rows);
});
