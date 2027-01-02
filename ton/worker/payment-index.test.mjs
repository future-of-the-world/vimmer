import test from 'node:test';
import assert from 'node:assert/strict';
import { database } from '../sim/discovery-db.mjs';
import { database as bindings } from './drawing-store.mjs';
import { verifyDeliveries, saleWrites } from './payment-index.mjs';
import { mintRequest } from './mint-request.mjs';

const id = 'ab'.repeat(32),
  payer = '0:' + '1'.padStart(64, '0'),
  issuer = '0:' + '02'.repeat(32);
const config = { network: 'testnet', vimmersAddress: issuer };
const lt = n => String(n).padStart(20, '0');
test('multi-wallet delivery, compaction and recovery require exact evidence even out of order', async t => {
  const DB = database(t),
    txs = [];
  const compactSales = (db, ids) => bindings(db).batch(saleWrites(ids));
  DB.prepare("INSERT OR IGNORE INTO registered_items(id,registered_lt) VALUES(?,'1'),(?,'1')").bind(id, id).run();
  assert.equal(DB.prepare('select n from registered_total').first().n, 1);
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
  await verifyDeliveries(DB, async (path, p) => {
    assert.equal(path, 'transactions');
    assert.equal(p.getAll('account').length, 100);
    return JSON.stringify({ transactions: txs.reverse() });
  });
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

test('retry a crowded wallet by message without treating an unrelated delivery as proof', async t => {
  const db = database(t);
  db.prepare(
    "insert into payment_receipts(message,payer,token,issuer,lt,kind,amount) values('abc',?,'ff',?,?,'refunded','10')",
  )
    .bind(payer, issuer, lt(3))
    .run();
  const row = () => db.prepare('select delivered from payment_receipts').first().delivered;
  let calls = 0;
  const index = async (path, p) => {
    calls++;
    if (path === 'transactions') return JSON.stringify({ transactions: [] });
    assert.equal(path, 'transactionsByMessage');
    assert.equal(p.get('direction'), 'in');
    assert.equal(p.get('msg_hash'), 'abc');
    return JSON.stringify({
      transactions: [
        {
          account: payer,
          finality: 'finalized',
          description: { aborted: false },
          in_msg: { hash: 'abc', destination: payer, source: issuer, value: '10', created_lt: '3', bounced: false },
        },
      ],
    });
  };
  await verifyDeliveries(db, index);
  assert.equal(row(), 0);
  await verifyDeliveries(db, index);
  assert.equal(calls, 1);
  db.prepare('update payment_receipts set checked=1').run();
  await verifyDeliveries(db, index);
  assert.equal(row(), 1);
  assert.equal(calls, 3);
});
