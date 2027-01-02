import test from 'node:test';
import assert from 'node:assert/strict';
import { beginCell } from '@ton/core';
import { database } from '../sim/discovery-db.mjs';
import { database as binding } from './drawing-store.mjs';
import { dispatch, publications, consumeEvent, recordPayments } from './event-journal.mjs';
import { verifyDeliveries, compactSales } from './payment-index.mjs';
import { mintRequest } from './mint-request.mjs';

const id = 'ab'.repeat(32),
  payer = '0:' + '1'.padStart(64, '0'),
  issuer = '0:' + '02'.repeat(32);
const config = { network: 'testnet', vimmersAddress: issuer },
  scope = 'testnet:' + issuer;
function fixture(t) {
  function bucket() {
    const files = new Map();
    return {
      files,
      async get(k) {
        const v = files.get(k);
        return v && { arrayBuffer: () => v };
      },
      async put(k, v) {
        if (files.has(k)) return null;
        files.set(k, v);
        return {};
      },
    };
  }
  const sent = [];
  const queue = { sendBatch: messages => sent.push(...messages.map(m => m.body)) };
  const DB = database(t);
  DB.prepare("INSERT OR IGNORE INTO registered_items(id,registered_lt) VALUES(?,'1'),(?,'1')").bind(id, id).run();
  assert.equal(DB.prepare('select n from registered_total').first().n, 1);
  return { DB, EVENTS: bucket(), DRAWINGS: bucket(), sent, PUBLICATION: queue, PAYMENTS: queue };
}
const lt = n => String(n).padStart(20, '0');
async function stage(env, n) {
  const state = beginCell().storeUint(n, 8).endCell();
  const jobs = publications(env, scope);
  await jobs.stage({
    id,
    lt: lt(n),
    hash: String(n),
    name: 'First',
    owner: String(n),
    address: payer,
    art: 'YQ==',
    state: state.hash().toString('hex'),
    boc: state.toBoc().toString('base64'),
  });
  await binding(env.DB).batch(await jobs.commit([]));
}
test('private journal survives lost dispatch, digest mismatch, partial upload, stale owner and duplicate delivery', async t => {
  const env = fixture(t),
    { DB, sent } = env;
  const owner = () => DB.prepare('select owner from registered_items').first().owner;
  const consume = (msg, render = v => v) => consumeEvent(env, config, msg, () => Buffer.from(id, 'hex'), render);
  await stage(env, 2);
  await dispatch(env, 'publication');
  await dispatch(env, 'publication');
  assert.equal(sent.length, 1);
  DB.prepare('update event_outbox set due=0').run();
  await dispatch(env, 'publication');
  assert.deepEqual(sent[0], sent[1]);
  const [[key, bytes]] = env.EVENTS.files;
  env.EVENTS.files.set(key, new Uint8Array());
  await assert.rejects(consume(sent[0]), /digest/);
  env.EVENTS.files.set(key, bytes);
  await assert.rejects(
    consume(sent[0], () => {
      throw Error('render failed');
    }),
    /render failed/,
  );
  assert.equal(owner(), null);
  await stage(env, 3);
  await dispatch(env, 'publication');
  await consume(sent[2]);
  await consume(sent[1]);
  await consume(sent[0]);
  assert.equal(owner(), '3');
  assert.equal(DB.prepare('select lt from item_rent').first().lt, lt(3));
  assert.equal(DB.prepare('select count(*) n from event_outbox').first().n, 0);
  assert.equal(env.DRAWINGS.files.size, 4);
});
test('multi-wallet delivery, compaction and recovery require exact evidence even out of order', async t => {
  const env = fixture(t),
    { DB } = env;
  const proofs = [],
    txs = [];
  for (let i = 0; i < 100; i++) {
    const a = '0:' + i.toString(16).padStart(64, '0');
    DB.prepare(
      "insert into payment_receipts(message,payer,token,issuer,lt,kind,id,amount) values(?,?,'aa',?,?,'minted',?,'10')",
    )
      .bind('m' + i, a, issuer, lt(3), id)
      .run();
    txs.push({
      account: a,
      finality: 2,
      description: { aborted: false },
      in_msg: { hash: 'm' + i, destination: a, source: issuer, bounced: false, value: '10', created_lt: '3' },
    });
  }
  txs[0].description.aborted = true;
  txs[2].in_msg.bounced = true;
  txs[3].emulated = true;
  txs[4].in_msg.value = '9';
  await verifyDeliveries(
    DB,
    async (path, p) => {
      assert.equal(path, 'transactions');
      assert.equal(p.getAll('account').length, 100);
      return JSON.stringify({ transactions: txs.reverse() });
    },
    rows => proofs.push(...rows),
  );
  assert.equal(proofs.length, 96);
  await recordPayments(env, scope, { proofs });
  await dispatch(env, 'payments');
  await consumeEvent(env, config, env.sent[0]);
  assert.equal(DB.prepare('select sum(delivered) n from payment_receipts').first().n, 96);
  DB.prepare("insert into payment_quotes values('q',?,'aa',?,?,'pricing','First',?,'10',null)")
    .bind(payer, id, issuer, lt(2))
    .run();
  const batch = async () =>
    await (await mintRequest(config, DB, { operation: 'outcomes', payer, tokens: ['aa', 'bb'] })).json();
  await compactSales(DB, [id]);
  assert.equal((await batch())[0].state, 'submitted');
  DB.prepare('update registered_items set owner=?,registered_lt=?').bind(payer, lt(2)).run();
  await compactSales(DB, [id]);
  assert.equal(DB.prepare('select count(*) n from published_sales').first().n, 1);
  assert.equal(DB.prepare('select count(*) n from payment_quotes').first().n, 0);
  assert.deepEqual(await batch(), [{ id, state: 'minted', item: true }, null]);
  DB.prepare("insert into payment_quotes values('q',?,'aa',?,?,'pricing','First',?,'10',null)")
    .bind(payer, id, issuer, lt(2))
    .run();
  assert.equal(DB.prepare('select count(*) n from payment_quotes').first().n, 0);
  DB.prepare("insert into payment_quotes values('other',?,'aa',?,?,'pricing','First',?,'10',null)")
    .bind(payer, id, issuer, lt(2))
    .run();
  await assert.rejects(batch(), /Ambiguous/);
});
