import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {DatabaseSync} from 'node:sqlite';
import {Address,beginCell} from '@ton/core';
import {code} from '../cli/testnet.mjs';
import {aggregate} from './activity.mjs';
import {status} from './status.mjs';

const addr = n=>new Address(0,Buffer.alloc(32,n));
const collection = addr(1),controller = addr(2),pricing = addr(3);
const scope = 'testnet:'+collection.toRawString();
const hash = n=>BigInt(n).toString(16).padStart(64,'0');
const time = 1900000000;
const body = op=>beginCell().storeUint(op,32);
const msg = builder=>({message_content:{body:builder.endCell().toBoc().toString('base64')}});
const receipt = owner=>msg(body(0x444f4e49).storeUint(0,320).storeBit(1).storeRef(beginCell()
  .storeAddress(addr(4)).storeAddress(addr(5)).storeAddress(owner).storeRef(beginCell())));
const split = beginCell();
for (const amount of [9007199254740993n,1n,2n,3n,4n,5n,6n,7n]) split.storeCoins(amount);
const distribution = msg(body(0x53504c54).storeUint(1,64).storeAddress(addr(6)).storeRef(split));

function database(t) {
  const db = new DatabaseSync(':memory:');
  t.after(()=>db.close());
  db.exec(readFileSync(new URL('./monitoring.sql',import.meta.url),'utf8'));
  return {
    prepare(sql) {
      return {bind:(...args)=>({
        first:()=>db.prepare(sql).get(...args),
        run:()=>db.prepare(sql).run(...args),
        all:()=>({results:db.prepare(sql).all(...args)}),
      })};
    },
    batch(statements) {
      db.exec('BEGIN');
      try {
        const results = statements.map(stmt=>stmt.all());
        db.exec('COMMIT');
        return results;
      } catch (e) { db.exec('ROLLBACK'); throw e; }
    },
  };
}

async function fixture() {
  const history = new Map(),health = {};
  for (const [role,address,rows] of [
    ['collection',collection,[{out_msgs:[receipt(addr(6))]},{out_msgs:[receipt(null)]}]],
    ['controller',controller,[
      {in_msg:{...msg(body(0x504d494e)),source:pricing.toRawString()},out_msgs:[msg(body(0x43484b21))]},
      {in_msg:distribution},
      {in_msg:distribution,account_state_before:{data_hash:hash(3)}}, // ignored duplicate
      {in_msg:distribution,description:{aborted:true}},
      {out_msgs:[{...msg(body(0x52454a32)),value:'23'}]},
    ]],
    ['pricing',pricing,[controller,addr(9)].map(a=>({
      in_msg:msg(body(0x514d494e).storeUint(1,128).storeAddress(a)),out_msgs:[msg(body(0x4d464149))],
    }))],
  ]) {
    const account = address.toRawString();
    const code_hash = (await code('core/'+role)).hash().toString('base64');
    history.set(account,rows.map((fields,i)=>({account,lt:String(i+1),prev_trans_lt:String(i),
      hash:hash(i+1),prev_trans_hash:hash(i),now:time-86400,finality:2,description:{aborted:false},
      account_state_before:{data_hash:hash(i)},account_state_after:{data_hash:hash(i+1),code_hash},out_msgs:[],...fields})));
    health[role] = {status:'active',lastTransactionLt:String(rows.length),lastHash:hash(rows.length)};
  }
  const core = {address:collection.toRawString(),controller:controller.toRawString(),pricing:pricing.toRawString(),health};
  const snapshot = {block:{time},history:async(a,lt)=>({transactions:history.get(a).slice(Number(lt))})};
  return {scope,core,snapshot,history};
}

test('historical activity has one atomic cursor, ignores replays and keeps exact settlement amounts',async t=>{
  const db = database(t), sample = await fixture();
  const read = ()=>JSON.parse(db.prepare('SELECT state FROM activity WHERE scope=?').bind(scope).first()?.state ?? 'null');
  const tx = sample.history.get(controller.toRawString())[1];
  tx.prev_trans_hash=hash(9);
  await assert.rejects(aggregate(db,sample),/Incomplete/);
  assert.equal(read(),null);
  tx.prev_trans_hash=hash(1);
  tx.finality=1;
  await aggregate(db,sample);
  assert.equal(read().complete,false);
  assert.equal(read().totals.admitted,1);
  tx.finality=2;
  await Promise.all([aggregate(db,sample),aggregate(db,sample)]);
  await aggregate(db,sample);
  const {published:{totals,through},complete} = read();
  assert(complete);
  assert.equal(through,time);
  assert.deepEqual(totals,{registered:1,admitted:1,settled:1,refunded:1,declined:1,
    revenue:'9007199254741021',refunds:'23',treasury:'9007199254740993',collection:'1',
    controller:'2',validator:'3',workers:'4',pricing:'5',drawings:'6',names:'7'});
  assert.deepEqual(JSON.parse(db.prepare('SELECT totals FROM daily WHERE scope=?').bind(scope).first().totals),totals);
  sample.snapshot.block.time++;
  sample.core.health.controller.lastHash=hash(9);
  await assert.rejects(aggregate(db,sample),/head mismatch/);
  assert.equal(read().published.through,time);
});

test('status is scope-bound and conditional; discovery is not required to read public history',async t=>{
  const MONITOR = database(t), sample = await fixture(), store = new Map();
  const cache = {match:async key=>store.get(key)?.clone(),put:async(key,res)=>store.set(key,res)};
  const DB = {prepare:()=>({bind:()=>({first:()=>null})})};
  const get = (key=scope,options)=>status(new Request('https://vimmers.dev/api/status',options),
    {MONITOR,DB},{waitUntil:()=>{}},key,cache);
  assert.equal((await get()).status,503);
  assert.equal((await get(scope,{method:'POST'})).status,405);
  await aggregate(MONITOR,sample);
  MONITOR.prepare('INSERT INTO snapshots VALUES(?,?,?,?,?)').bind(scope,time,time,1,JSON.stringify(sample.core)).run();
  const response = await get(),data = await response.json();
  assert.equal(data.activity.days.length,30);
  assert.equal(data.activity.days.at(-2).registered,1);
  assert.equal(data.activity.days.at(-1).registered,0);
  assert.equal(data.activity.totals.settled,1);
  assert(!('streams' in data.activity));
  assert.equal((await get('other')).status,503);
  sample.snapshot.block.time+=900;
  sample.core.health.pricing.lastTransactionLt='3';
  await aggregate(MONITOR,sample);
  store.clear();
  const delayed = await (await get()).json();
  assert.equal(delayed.activity.complete,false);
  assert.equal(delayed.activity.through,time);
  assert.deepEqual(delayed.activity.totals,data.activity.totals);
  assert.deepEqual(delayed.activity.days,data.activity.days);
  assert.equal((await get(scope,{headers:{'If-None-Match':response.headers.get('etag')}})).status,200);
  const latest = await get();
  assert.equal((await get(scope,{headers:{'If-None-Match':latest.headers.get('etag')}})).status,304);
});
