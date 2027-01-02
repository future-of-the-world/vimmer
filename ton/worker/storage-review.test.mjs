import test from 'node:test';
import assert from 'node:assert/strict';
import { Address, beginCell, Dictionary, storeAccountStorage, storeShardAccount } from '@ton/core';
import { database } from '../sim/discovery-db.mjs';
import { stateCell, storageRenewal } from '../protocol/storage-renewal.mjs';
import { reviewChanges, reviewStorage, repriceStorage, treasuryProposal } from './storage-review.mjs';

const time = 1900000000;
const rate = { since: 0, cell: 135n, bit: 0n };
const snapshot = { block: { time, rate }, schedule: [rate] };
const reference = async () => snapshot;
function item(n = 1, lt = 9007199254740993n, coins = 100000000n, dictionary = false) {
  const id = n.toString(16).padStart(64, '0');
  const addr = new Address(0, Buffer.from(id, 'hex')),
    address = addr.toRawString();
  const code = beginCell().storeUint(42, 8).endCell(),
    data = beginCell().storeRef(code).storeUint(n, 32).endCell();
  const init = { code, data },
    backup = stateCell(init),
    state = backup.hash().toString('hex');
  const storage = { lastTransLt: lt + 2n, balance: { coins }, state: { type: 'active', state: init } };
  const bits = beginCell().store(storeAccountStorage(storage)).endCell().bits.length + 40;
  const account = {
    addr,
    storage,
    storageStats: { used: { cells: 3n, bits: BigInt(bits) }, lastPaid: time - 1, storageExtra: null, duePayment: null },
  };
  if (dictionary) {
    // The code cell is also referenced by data. TON charges for it once
    // but its storage dictionary records both incoming edges.
    const refs = Dictionary.empty(Dictionary.Keys.Buffer(32), Dictionary.Values.BigUint(34));
    refs.set(code.hash(), 8n);
    refs.set(data.hash(), 4n);
    const dict = beginCell().storeDictDirect(refs).endCell();
    account.storageStats.storageExtra = { dictHash: BigInt('0x' + dict.hash().toString('hex')) };
  }
  const shard = beginCell()
    .store(storeShardAccount({ account, lastTransactionLt: lt, lastTransactionHash: lt + BigInt(n) }))
    .endCell();
  const digest = shard.refs[0].hash().toString('base64'),
    hash = (lt + BigInt(n)).toString(16).padStart(64, '0');
  const tx = {
    lt: String(lt),
    account: address,
    hash: Buffer.from(hash, 'hex').toString('base64'),
    account_state_after: { hash: digest },
    out_msgs: [{}],
    finality: 'finalized',
    emulated: false,
    now: time - 1,
  };
  const body = {
    address,
    account_state_hash: digest,
    last_transaction_hash: tx.hash,
    last_transaction_lt: tx.lt,
    balance: String(coins),
    status: 'active',
    extra_currencies: {},
    code_boc: code.toBoc().toString('base64'),
    data_boc: data.toBoc().toString('base64'),
  };
  return { id, address, lt: String(lt).padStart(20, '0'), state, hash, tx, body, shard, backup, account };
}

function publish(db, { id, address, lt, state, hash }) {
  db.prepare("INSERT OR REPLACE INTO registered_items(id,address,registered_lt,lt,hash) VALUES(?,?,'1',?,?)")
    .bind(id, address, lt, hash)
    .run();
  db.prepare('INSERT OR REPLACE INTO item_rent(id,lt,state) VALUES(?,?,?)').bind(id, lt, state).run();
}
const bucket = x => ({ get: async () => new Response(x.backup.toBoc()) });
const row = db => db.prepare('SELECT * FROM item_rent').first();
const price = (db, since) =>
  db
    .prepare("INSERT OR REPLACE INTO live_status VALUES(1,'collection',1,1,1,?)")
    .bind(JSON.stringify({ rate: { since } }))
    .run();

test('batched Item rent uses the verified cursor and reprices without extending archive deadlines', async t => {
  const db = database(t);
  const items = Array.from({ length: 101 }, (_, i) => item(i + 1, undefined, undefined, i % 2 === 0));
  const bodies = new Map(items.map(x => [x.address, x.body]));
  for (const x of items) publish(db, x);
  let calls = 0;
  const index = async (path, q) => {
    assert.equal(path, 'transactions');
    const accounts = q.getAll('account');
    assert.equal(accounts.length, ++calls === 1 ? 100 : 1);
    assert.equal(q.get('start_lt'), items[0].tx.lt);
    return JSON.stringify({
      transactions: accounts.reverse().map(a => items.find(x => x.address === Address.parse(a).toRawString()).tx),
    });
  };
  await reviewChanges(db, bodies, index, reference);
  assert.equal(calls, 2);
  assert.equal(db.prepare("SELECT count(*) n FROM item_rent WHERE status='funded'").first().n, 101);
  assert.equal(db.prepare('SELECT count(*) n FROM item_storage WHERE cells=3').first().n, 101);
  const deadline = row(db).review;
  await reviewChanges(db, bodies, index, reference);
  assert.equal(calls, 2);
  const high = { since: time + 5, bit: 50n, cell: 135000n },
    now = time + 100;
  price(db, high.since);
  const schedule = [rate, high];
  await repriceStorage(db, async () => ({ block: { time: now, rate: high }, schedule }));
  const sample = items[0];
  const expected = storageRenewal({
    account: sample.account,
    address: sample.account.addr,
    backup: sample.backup,
    schedule,
    now,
  });
  assert.equal(row(db).amount, String(expected.value));
  assert.equal(row(db).status, 'renew');
  assert(row(db).review < deadline);
  const normal = { ...rate, since: now + 1 };
  price(db, normal.since);
  await repriceStorage(db, async () => ({ block: { time: now + 2, rate: normal }, schedule: [...schedule, normal] }));
  assert.equal(row(db).status, 'funded');
  assert.equal(row(db).amount, null);
  assert(row(db).review < deadline);
});

test('a price change keeps frozen warnings and schedules uncached Items for exact reads', async t => {
  const db = database(t);
  const x = item();
  publish(db, x);
  db.prepare("UPDATE item_rent SET status='frozen',amount='900',review=?,measured=?,rate=0")
    .bind(time + 3600, time)
    .run();
  const next = { ...rate, since: time + 1 };
  price(db, next.since);
  await repriceStorage(db, async () => ({ block: { time: time + 5, rate: next }, schedule: [rate, next] }));
  assert.equal(row(db).review, 0);
  assert.equal(row(db).status, 'frozen');
  assert.equal(row(db).amount, '900');
  assert.equal(row(db).rate, null);
});

test('incomplete or conflicting history leaves durable work for a pinned review', async t => {
  const db = database(t),
    x = item();
  publish(db, x);
  const bodies = new Map([[x.address, x.body]]);
  await assert.rejects(
    reviewChanges(
      db,
      bodies,
      async () => {
        throw Error('offline');
      },
      reference,
    ),
    /offline/,
  );
  for (const change of [
    null,
    { emulated: true },
    { finality: 'pending' },
    { now: time + 1 },
    { now: time - 2 },
    { lt: '1' },
    { out_msgs: [] },
    { account_state_after: { hash: 'wrong' } },
    { hash: 'wrong' },
  ]) {
    await reviewChanges(
      db,
      bodies,
      async () => JSON.stringify({ transactions: change ? [{ ...x.tx, ...change }] : [] }),
      reference,
    );
    assert.equal(row(db).status, 'pending');
  }
  assert.equal(db.prepare('SELECT count(*) n FROM item_storage').first().n, 0);
  await reviewStorage(db, bucket(x), async () => ({ ...snapshot, account: async () => x.shard }));
  assert.equal(row(db).status, 'funded');
  assert.equal(db.prepare('SELECT coins FROM item_storage').first().coins, x.body.balance);
});

test('a same-state sponsor top-up supersedes delayed exact and batched reads; proposals check live credit', async t => {
  const db = database(t),
    x = item(1, 20n, 1n),
    top = item(1, 22n);
  assert.equal(x.state, top.state);
  for (const exact of [true, false]) {
    publish(db, x);
    const advance = () => publish(db, top);
    if (exact)
      await reviewStorage(db, bucket(x), async () => ({
        ...snapshot,
        account: async () => {
          advance();
          return x.shard;
        },
      }));
    else
      await reviewChanges(
        db,
        new Map([[x.address, x.body]]),
        async () => {
          advance();
          return JSON.stringify({ transactions: [x.tx] });
        },
        reference,
      );
    assert.equal(row(db).lt, top.lt);
    assert.equal(row(db).status, 'pending');
    assert.equal(db.prepare('SELECT count(*) n FROM item_storage').first().n, 0);
  }
  publish(db, x);
  await reviewChanges(
    db,
    new Map([[x.address, x.body]]),
    async () => JSON.stringify({ transactions: [x.tx] }),
    reference,
  );
  assert.equal(row(db).status, 'renew');
  const request = { db, bucket: bucket(x), treasury: x.account.addr, limit: 1000000000n };
  assert.equal(await treasuryProposal({ ...request, snapshot: { ...snapshot, account: async () => top.shard } }), null);
  db.prepare('update item_rent set review=0').run();
  await reviewStorage(db, bucket(x), async () => ({ ...snapshot, account: async () => top.shard }));
  assert.equal(row(db).status, 'funded');
  assert.equal(db.prepare('SELECT count(*) n FROM item_storage').first().n, 0);
});
