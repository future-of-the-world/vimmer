import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { Address, beginCell } from '@ton/core';
import { code } from '../cli/testnet.mjs';
import { aggregate as replay } from './activity.mjs';
const aggregate = (db, sample) => replay(nodeEngine(), db, sample);
import { drawingRequest } from '../worker/drawing-store.mjs';
import { nodeEngine } from '../build/data-engine.mjs';

const addr = n => new Address(0, Buffer.alloc(32, n));
const collection = addr(1),
  controller = addr(2),
  pricing = addr(3);
const scope = 'testnet:' + collection.toRawString();
const hash = n => BigInt(n).toString(16).padStart(64, '0');
const time = 1900000000;
const body = op => beginCell().storeUint(op, 32);
const msg = builder => ({ message_content: { body: builder.endCell().toBoc().toString('base64') } });
// Messages as TON Center reports them: the opcode in hex, or null for an empty body.
const from = (source, op, m = msg(op == null ? beginCell() : body(op))) => ({
  opcode: op == null ? null : '0x' + op.toString(16),
  source: source.toRawString(),
  ...m,
});
const to = (dest, op, m = msg(op == null ? beginCell() : body(op))) => ({
  opcode: op == null ? null : '0x' + op.toString(16),
  destination: dest.toRawString(),
  ...m,
});
const receipt = owner =>
  msg(
    body(0x444f4e49)
      .storeUint(0, 320)
      .storeBit(1)
      .storeRef(beginCell().storeAddress(addr(4)).storeAddress(addr(5)).storeAddress(owner).storeRef(beginCell())),
  );
const quote = a => msg(body(0x514d494e).storeUint(1, 128).storeAddress(a));
const split = beginCell();
for (const amount of [9007199254740993n, 1n, 2n, 3n, 4n, 5n, 6n, 7n]) split.storeCoins(amount);
const distribution = msg(body(0x53504c54).storeUint(1, 64).storeAddress(addr(6)).storeRef(split));
const settlement = [to(addr(7)), to(addr(8)), to(addr(6))]; // shares, then the payer's change

function database(t) {
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  db.exec(readFileSync(new URL('./monitoring.sql', import.meta.url), 'utf8'));
  return {
    prepare(sql) {
      return {
        bind: (...args) => ({
          first: () => db.prepare(sql).get(...args),
          run: () => db.prepare(sql).run(...args),
          all: () => ({ results: db.prepare(sql).all(...args) }),
        }),
      };
    },
    batch(statements) {
      db.exec('BEGIN');
      try {
        const results = statements.map(stmt => stmt.all());
        db.exec('COMMIT');
        return results;
      } catch (e) {
        db.exec('ROLLBACK');
        throw e;
      }
    },
  };
}

// TON Center reports an account's state only around a block: before its first
// transaction there and after its last. A mint touches the Collection five
// times in one block and settles the Controller between other transactions.
async function fixture() {
  const history = new Map(),
    health = {};
  for (const [role, address, blocks] of [
    [
      'collection',
      collection,
      [
        [
          {
            in_msg: from(controller, null),
            account_state_before: { account_status: 'uninit', code_hash: null, data_hash: null },
          },
        ], // deployment
        [{ out_msgs: [to(controller, 0x444f4e49, receipt(addr(6)))] }],
        [{ out_msgs: [to(controller, 0x444f4e49, receipt(null))] }],
        [
          { in_msg: from(controller, 0x49534654), out_msgs: [to(addr(8), 0x494e5354)] },
          { in_msg: from(addr(8), 0x53454144), out_msgs: [to(addr(9), 0x50414745)] },
          { in_msg: from(addr(9), 0x50414744), out_msgs: [to(addr(8), 0x50414745)] },
          { in_msg: from(addr(8), 0x50414744), out_msgs: [to(controller, 0x444f4e49, receipt(addr(6)))] },
          { in_msg: from(controller, null) },
        ],
      ],
    ],
    [
      'controller',
      controller,
      [
        [
          { in_msg: from(pricing, 0x504d494e), out_msgs: [to(addr(9), 0x43484b21)] },
          { in_msg: from(pricing, 0x53504c54, distribution), out_msgs: settlement },
          { in_msg: from(collection, 0x444f4e49) },
        ],
        [
          { in_msg: from(pricing, null) },
          { in_msg: from(pricing, 0x53504c54, distribution), out_msgs: [to(addr(6))] }, // ignored duplicate
          { out_msgs: [{ ...to(addr(6), 0x52454a32), value: '23' }] },
        ],
        [{ in_msg: from(pricing, 0x53504c54, distribution), out_msgs: settlement }],
        [{ in_msg: from(pricing, 0x53504c54, distribution), account_state_after: { data_hash: hash(7) } }], // ignored duplicate
        [{ in_msg: from(pricing, 0x53504c54, distribution), description: { aborted: true } }],
      ],
    ],
    [
      'pricing',
      pricing,
      [
        [
          ...[controller, addr(9)].map(a => ({
            in_msg: from(controller, 0x514d494e, quote(a)),
            out_msgs: [to(controller, 0x4d464149)],
          })),
        ],
      ],
    ],
  ]) {
    const account = address.toRawString();
    const code_hash = (await code('mint/' + role)).hash().toString('base64');
    const edge = i => ({ account_status: 'active', code_hash, data_hash: hash(i) });
    const none = { account_status: null, code_hash: null, data_hash: null };
    const rows = [];
    let i = 0;
    for (const block of blocks)
      for (const [j, fields] of block.entries()) {
        const row = {
          account,
          lt: String(i + 1),
          prev_trans_lt: String(i),
          hash: hash(i + 1),
          prev_trans_hash: hash(i),
          now: time - 86400,
          finality: 2,
          description: { aborted: false },
          out_msgs: [],
          account_state_before: j === 0 ? edge(i) : none,
          account_state_after: j === block.length - 1 ? edge(i + 1) : none,
        };
        const { account_state_before, account_state_after, ...rest } = fields;
        Object.assign(row, rest);
        for (const [key, value] of Object.entries({ account_state_before, account_state_after })) {
          if (value) row[key] = { ...row[key], ...value };
        }
        rows.push(row);
        i++;
      }
    history.set(account, rows);
    health[role] = { status: 'active', lastTransactionLt: String(rows.length), lastHash: hash(rows.length) };
  }
  const report = {
    address: collection.toRawString(),
    controller: controller.toRawString(),
    pricing: pricing.toRawString(),
    health,
  };
  const snapshot = { block: { time }, history: async (a, lt) => ({ transactions: history.get(a).slice(Number(lt)) }) };
  return { scope, report, snapshot, history };
}

test('historical activity has one atomic cursor, ignores replays and keeps exact settlement amounts', async t => {
  const db = database(t),
    sample = await fixture();
  const read = () =>
    JSON.parse(db.prepare('SELECT state FROM activity WHERE scope=?').bind(scope).first()?.state ?? 'null');
  const tx = sample.history.get(controller.toRawString())[1];
  tx.prev_trans_hash = hash(9);
  await assert.rejects(aggregate(db, sample), /Incomplete/);
  assert.equal(read(), null);
  tx.prev_trans_hash = hash(1);
  tx.finality = 1;
  await aggregate(db, sample);
  assert.equal(read().complete, false);
  assert.equal(read().totals.admitted, 1);
  tx.finality = 2;
  await Promise.all([aggregate(db, sample), aggregate(db, sample)]);
  await aggregate(db, sample);
  const {
    published: { totals, through },
    complete,
  } = read();
  assert(complete);
  assert.equal(through, time);
  assert.deepEqual(totals, {
    registered: 2,
    admitted: 1,
    settled: 2,
    refunded: 1,
    declined: 1,
    revenue: '18014398509482042',
    refunds: '23',
    treasury: '18014398509481986',
    collection: '2',
    controller: '4',
    validator: '6',
    workers: '8',
    pricing: '10',
    drawings: '12',
    names: '14',
  });
  assert.deepEqual(JSON.parse(db.prepare('SELECT totals FROM daily WHERE scope=?').bind(scope).first().totals), totals);
  sample.snapshot.block.time++;
  sample.report.health.controller.lastHash = hash(99);
  await assert.rejects(aggregate(db, sample), /head mismatch/);
  assert.equal(read().published.through, time);
});

test('status reads live state without a writer, independently of historical publication', async t => {
  const MONITOR = database(t),
    sample = await fixture();
  sample.scope = 'engine:' + scope;
  let observed = time;
  const DB = {
    prepare: () => ({
      bind: key => ({
        all: () => ({
          results:
            key === scope && observed
              ? [{ observed, reference: time, seqno: 1, data: JSON.stringify(sample.report), ready: 1, registered: 2 }]
              : [],
        }),
      }),
    }),
  };
  const get = (key = scope, options) =>
    drawingRequest(new Request('https://vimmer.dev/api/status', options), { MONITOR, DB }, key, nodeEngine());
  observed = 0;
  assert.equal((await get()).status, 503);
  assert.equal((await get(scope, { method: 'POST' })).status, 405);
  await aggregate(MONITOR, sample);
  observed = time;
  const response = await get(),
    data = await response.json();
  assert.equal(data.activity.days.length, 30);
  assert.equal(data.activity.days.at(-2).registered, 2);
  assert.equal(data.activity.days.at(-1).registered, 0);
  assert.equal(data.activity.totals.settled, 2);
  assert(!('streams' in data.activity));
  assert.equal((await get('other')).status, 503);
  sample.snapshot.block.time += 900;
  sample.report.health.pricing.lastTransactionLt = '3';
  await aggregate(MONITOR, sample);
  observed += 5;
  const delayed = await (await get()).json();
  assert.equal(delayed.observed, time + 5);
  assert.equal(delayed.activity.complete, false);
  assert.equal(response.headers.get('Cache-Control'), 'no-store');
  assert.equal(delayed.activity.through, time);
  assert.deepEqual(delayed.activity.totals, data.activity.totals);
  assert.deepEqual(delayed.activity.days, data.activity.days);
  assert.equal((await get(scope, { headers: { 'If-None-Match': response.headers.get('etag') } })).status, 200);
  const latest = await get();
  assert.equal((await get(scope, { headers: { 'If-None-Match': latest.headers.get('etag') } })).status, 304);
});
