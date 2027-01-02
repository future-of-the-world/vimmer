import { Address, Cell, loadShardAccount } from '@ton/core';
import { storageRenewal } from '../protocol/storage-renewal.mjs';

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
export async function renewalMessage(row, bucket, snapshot) {
  const address = Address.parse(row.address);
  const account = loadShardAccount((await snapshot.account(address)).beginParse()).account;
  const backup = await readBackup(bucket, row.state);
  return storageRenewal({ address, account, backup, schedule: snapshot.schedule, now: snapshot.block.time });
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
        .prepare(`SELECT i.address,r.state,r.amount,r.id FROM item_rent r JOIN registered_items i ON i.id=r.id
 WHERE r.amount IS NOT NULL ORDER BY r.measured,r.id LIMIT 1`)
        .first();
  if (!row) return null;
  const message = await renewalMessage(row, bucket, snapshot);
  if (!message) return null;
  if (message.value > limit) throw Error('Storage renewal exceeds budget');
  return { from: treasury, id: row.id, message, measured: snapshot.block.time };
}

export async function reviewStorage(db, bucket, reference) {
  // Use two bounded index seeks. A full table scan or a block lookup
  // every idle cycle would make the cost grow with the number of NFTs.
  const row = await db
    .prepare(`WITH candidate(id) AS (
    SELECT coalesce(
      (SELECT id FROM item_rent WHERE rate < (SELECT json_extract(data,'$.rate.since') FROM live_status)
        ORDER BY rate,review LIMIT 1),
      (SELECT id FROM item_rent WHERE review<=unixepoch() ORDER BY review,id LIMIT 1)
    )
  ) SELECT r.id,r.state,i.address FROM candidate c JOIN item_rent r ON r.id=c.id
    JOIN registered_items i ON i.id=r.id`)
    .first();
  if (!row) return;
  const snapshot = await reference();
  const { time, rate } = snapshot.block;
  let status = 'funded',
    amount = null;
  try {
    const msg = await renewalMessage(row, bucket, snapshot);
    if (msg) {
      status = msg.init ? 'frozen' : 'renew';
      amount = String(msg.value);
    }
  } catch (error) {
    status = 'unverified';
    console.error('[storage]', row.id, String(error));
  }
  const review = time + (status === 'funded' ? 30 * 86400 : 3600);
  await db
    .prepare(
      'UPDATE item_rent SET status=?,amount=?,review=?,measured=?,rate=? WHERE id=? AND state=? AND (measured IS NULL OR measured<=?)',
    )
    .bind(status, amount, review, time, rate.since, row.id, row.state, time)
    .run();
  return true;
}
