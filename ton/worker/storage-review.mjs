import { Address, Cell, loadShardAccount } from '@ton/core';
import { observedItem } from './item-observation.mjs';
import { renewalAmount, storageRenewal } from '../protocol/storage-renewal.mjs';

const key = hash => 'state/' + hash + '.boc';

export async function backupState(bucket, hash, boc) {
  const state = Cell.fromBase64(boc);
  if (state.hash().toString('hex') !== hash) throw Error('Invalid backup');
  const saved = await bucket.put(key(hash), state.toBoc(), {
    onlyIf: new Headers({ 'If-None-Match': '*' }),
    httpMetadata: { contentType: 'application/octet-stream' },
  });
  if (!saved) await readBackup(bucket, hash);
}
async function readBackup(bucket, hash) {
  const object = await bucket.get(key(hash));
  if (!object) throw Error('Missing state archive');
  const [cell] = Cell.fromBoc(Buffer.from(await object.arrayBuffer()));
  if (cell.hash().toString('hex') !== hash) throw Error('State archive mismatch');
  return cell;
}

// Re-read before signing. A queued amount is a warning, never a payment
// instruction. Only this collection's most recently verified state is eligible.
async function checkRenewal(row, bucket, snapshot) {
  const address = Address.parse(row.address);
  const shard = loadShardAccount((await snapshot.account(address)).beginParse());
  if (row.lt && shard.lastTransactionLt < BigInt(row.lt)) throw Error('Stale Item snapshot');
  const { account, lastTransactionLt, lastTransactionHash } = shard;
  const current = row.lt && lastTransactionLt === BigInt(row.lt);
  if (current && lastTransactionHash.toString(16).padStart(64, '0') !== row.hash)
    throw Error('Item transaction mismatch');
  const backup = await readBackup(bucket, row.state);
  const message = storageRenewal({ address, account, backup, schedule: snapshot.schedule, now: snapshot.block.time });
  return { message, account: current && account.storage.state.type === 'active' ? account : null };
}

export async function renewalMessage(row, bucket, snapshot) {
  return (await checkRenewal(row, bucket, snapshot)).message;
}

// A signer must approve both the treasury and an upper spending limit.
// Repricing never signs or broadcasts. A fresh sponsor payment removes
// the need for a proposal even before the next background measurement.
export async function treasuryProposal({ db, bucket, snapshot, treasury, limit, claimPages = false }) {
  if (!(treasury instanceof Address) || treasury.workChain !== 0 || typeof limit !== 'bigint' || limit <= 0n)
    throw Error('Invalid treasury budget');
  const row = claimPages
    ? await db
        .prepare(
          `SELECT address,state,address AS id FROM claim_pages WHERE amount IS NOT NULL ORDER BY measured,address LIMIT 1`,
        )
        .first()
    : await db
        .prepare(`SELECT i.address,i.hash,r.state,r.amount,r.id,r.lt FROM item_rent r JOIN registered_items i ON i.id=r.id
 WHERE r.amount IS NOT NULL ORDER BY r.measured,r.id LIMIT 1`)
        .first();
  if (!row) return null;
  const message = await renewalMessage(row, bucket, snapshot);
  if (!message) return null;
  if (message.value > limit) throw Error('Storage renewal exceeds budget');
  return { from: treasury, id: row.id, message, measured: snapshot.block.time };
}

function measurement(row, block, value, status = value === null ? 'funded' : 'renew') {
  const { time, rate } = block;
  return {
    id: row.id,
    lt: row.lt,
    state: row.state,
    previous: row.measured,
    status,
    amount: value?.toString() ?? null,
    measured: time,
    rate: rate.since,
    review: time + (status === 'funded' ? 30 * 86400 : 3600),
  };
}

function basis(row, account) {
  const { used, lastPaid, duePayment } = account.storageStats;
  return {
    id: row.id,
    lt: row.lt,
    paid: lastPaid,
    cells: Number(used.cells),
    bits: Number(used.bits),
    coins: String(account.storage.balance.coins),
    debt: String(duePayment ?? 0n),
  };
}

// Compare the LT as well as StateInit: a sponsor can change only the
// balance while an earlier review is waiting on the provider or R2.
async function save(db, rows, inputs = null) {
  if (!rows.length) return;
  const updates = [
    db
      .prepare(`UPDATE item_rent AS r SET
 status=j.value->>'status',amount=j.value->>'amount',review=j.value->>'review',
 measured=j.value->>'measured',rate=j.value->>'rate'
 FROM json_each(?) j WHERE r.id=j.value->>'id' AND r.lt=j.value->>'lt' AND r.state=j.value->>'state'
 AND r.measured IS j.value->>'previous' AND (r.measured IS NULL OR r.measured<=j.value->>'measured')`)
      .bind(JSON.stringify(rows)),
  ];
  if (inputs?.length)
    updates.push(
      db
        .prepare(`INSERT OR REPLACE INTO item_storage
 SELECT r.id,r.lt,j.value->>'paid',j.value->>'cells',j.value->>'bits',j.value->>'coins',j.value->>'debt'
 FROM json_each(?) j JOIN item_rent r ON r.id=j.value->>'id' AND r.lt=j.value->>'lt'
 WHERE r.measured=? AND r.status IN ('funded','renew')`)
        .bind(JSON.stringify(inputs), rows[0].measured),
    );
  else if (inputs) {
    // A pinned read may be newer than the last indexed transaction. Don't
    // use the old balance for repricing while discovery catches up.
    const [row] = rows;
    updates.push(db.prepare('DELETE FROM item_storage WHERE id=? AND lt=?').bind(row.id, row.lt));
  }
  await db.batch(updates);
}

// Only committed ownership rows with durable backups are eligible. Dropping
// this in-memory batch on eviction leaves the durable review deadline intact.
export async function reviewChanges(db, bodies, index, reference) {
  const addresses = [...bodies.keys()];
  for (let i = 0; i < addresses.length; i += 100) {
    const { results } = await db
      .prepare(`SELECT r.id,r.lt,r.state,r.measured,i.address,i.hash
 FROM json_each(?) j JOIN registered_items i ON i.address=j.value
 JOIN item_rent r ON r.id=i.id AND r.lt=i.lt
 WHERE r.status='pending' AND i.stale=0`)
      .bind(JSON.stringify(addresses.slice(i, i + 100)))
      .all();
    if (!results.length) continue;
    // Logical times are zero-padded decimal strings, not JS-safe numbers.
    const earliest = BigInt(results.map(row => row.lt).sort()[0]);
    const q = new URLSearchParams({ sort: 'desc', limit: '500', start_lt: String(earliest) });
    for (const row of results) q.append('account', Address.parse(row.address).toString({ urlSafe: true }));
    const { transactions } = JSON.parse(await index('transactions', q));
    const byHash = new Map(transactions.map(tx => [tx.hash, tx]));
    const latest = results.reduce(
      (time, row) => Math.max(time, byHash.get(bodies.get(row.address).last_transaction_hash)?.now ?? 0),
      0,
    );
    const { block, schedule } = await reference(latest);
    const rows = [],
      inputs = [];
    for (const row of results) {
      try {
        const body = bodies.get(row.address);
        const account = observedItem(row, body, byHash.get(body.last_transaction_hash), block.time);
        if (!account) continue;
        const value = renewalAmount(account.storageStats, account.storage.balance.coins, schedule, block.time);
        rows.push(measurement(row, block, value));
        inputs.push(basis(row, account));
      } catch (error) {
        console.error('[Item observation]', row.id, String(error));
      }
    }
    await save(db, rows, inputs);
  }
}

// Reprice a bounded range from exact counters, without postponing the
// independent archive audit. Older installations without counters, frozen
// accounts and unverified states still take the pinned path.
export async function repriceStorage(db, reference) {
  const { results } = await db
    .prepare(`SELECT r.id,r.lt,r.state,r.review,r.measured,r.rate,r.status,r.amount,
 b.paid,b.cells,b.bits,b.coins,b.debt FROM item_rent r
 LEFT JOIN item_storage b ON b.id=r.id AND b.lt=r.lt AND r.status IN ('funded','renew')
 WHERE r.rate<(SELECT json_extract(data,'$.rate.since') FROM live_status)
 ORDER BY r.rate,r.review LIMIT 500`)
    .all();
  if (!results.length) return;
  const { block, schedule } = await reference();
  const updates = [];
  for (const row of results) {
    if (row.rate >= block.rate.since || row.measured > block.time) continue;
    if (!row.paid || row.review <= block.time || schedule[0].since > row.paid) {
      // Keep outstanding frozen/renew warnings until a fresh shard read.
      updates.push({ ...row, previous: row.measured, review: 0, rate: null });
      continue;
    }
    const stats = {
      lastPaid: row.paid,
      used: { cells: BigInt(row.cells), bits: BigInt(row.bits) },
      duePayment: BigInt(row.debt),
    };
    const value = renewalAmount(stats, BigInt(row.coins), schedule, block.time);
    const next = measurement(row, block, value);
    next.review = Math.min(row.review, next.review);
    updates.push(next);
  }
  await save(db, updates);
}

export async function reviewStorage(db, bucket, reference) {
  const row = await db
    .prepare(`SELECT r.id,r.lt,r.state,r.measured,i.address,i.hash FROM item_rent r
  JOIN registered_items i ON i.id=r.id WHERE r.review<=unixepoch() ORDER BY r.review,r.id LIMIT 1`)
    .first();
  if (!row) return;
  const snapshot = await reference();
  const { block } = snapshot;
  let result;
  const inputs = [];
  try {
    const { message, account } = await checkRenewal(row, bucket, snapshot);
    result = measurement(row, block, message?.value ?? null, message?.init ? 'frozen' : undefined);
    if (account) inputs.push(basis(row, account));
  } catch (error) {
    result = measurement(row, block, null, 'unverified');
    console.error('[storage]', row.id, String(error));
  }
  await save(db, [result], inputs);
  return true;
}
