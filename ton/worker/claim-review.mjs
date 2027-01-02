import { Address, Cell, loadShardAccount } from '@ton/core';
import { claimPage, claimPageAddress } from '../protocol/claim-storage.mjs';
import { stateCell, storageRenewal } from '../protocol/storage-renewal.mjs';
import { backupState, renewalMessage } from './storage-review.mjs';

function enqueue(db, { parent, address, key, depth, generation }) {
  const prefix = key
    .toString(16)
    .padStart(64, '0')
    .slice(0, depth / 4);
  return db
    .prepare('INSERT OR IGNORE INTO claim_pages(address,parent,prefix,generation) VALUES(?,?,?,?)')
    .bind(address.toRawString(), parent.toRawString(), prefix, generation?.toString() ?? null);
}

// Each call advances one due page; the background lane bounds each sweep.
// A new root is followed only after its registrar has acknowledged its birth.
// Child addresses and generations come directly from the immutable parent.
export async function reviewClaimPages(db, bucket, reference, directory) {
  if (!(await db.prepare('SELECT address FROM claim_pages LIMIT 1').first())) {
    const code = Cell.fromBase64(directory.ledger);
    const roots = [directory.issuers, directory.names].flatMap(group =>
      group.map((value, i) => {
        const parent = Address.parse(value),
          key = BigInt(i) << 252n;
        return enqueue(db, { parent, key, depth: 4, address: claimPageAddress(code, parent, key, 4) });
      }),
    );
    await db.batch(roots);
  }
  const row = await db
    .prepare(`SELECT * FROM claim_pages WHERE address=coalesce(
 (SELECT address FROM claim_pages WHERE rate<(SELECT json_extract(data,'$.rate.since') FROM live_status)
 ORDER BY rate,review LIMIT 1),
 (SELECT address FROM claim_pages WHERE review<=unixepoch() ORDER BY review,address LIMIT 1))`)
    .first();
  if (!row) return;
  const snapshot = await reference();
  const { time, rate } = snapshot.block;
  if (row.measured > time) throw Error('Stale page observation');
  const address = Address.parse(row.address),
    parent = Address.parse(row.parent),
    key = BigInt('0x' + row.prefix.padEnd(64, '0')),
    depth = row.prefix.length * 4;
  let generation = row.generation ? BigInt(row.generation) : null;
  let hash = row.state,
    status = 'unused',
    amount = null;
  const writes = [];
  try {
    if (!generation) {
      if (depth !== 4) throw Error('Unbound child page');
      const binding = await snapshot.claimRoot(parent, key);
      if (binding) {
        if (!binding.address.equals(address)) throw Error('Unexpected root page');
        generation = binding.generation;
      }
    }
    if (generation) {
      const account = loadShardAccount((await snapshot.account(address)).beginParse()).account;
      if (!account?.addr.equals(address)) throw Error('Missing claim page');
      let message;
      if (account.storage.state.type === 'active') {
        const init = account.storage.state.state;
        const { pages } = claimPage({ address, parent, generation, depth, key }, init);
        const backup = stateCell(init),
          digest = backup.hash().toString('hex');
        if (hash !== digest) {
          await backupState(bucket, digest, backup.toBoc().toString('base64'));
          hash = digest;
          for (const child of pages) writes.push(enqueue(db, child));
        }
        message = storageRenewal({ account, address, backup, schedule: snapshot.schedule, now: time });
      } else {
        if (!hash || account.storage.state.type !== 'frozen') throw Error('No restorable claim page');
        message = await renewalMessage(row, bucket, snapshot);
      }
      status = message?.init ? 'frozen' : message ? 'renew' : 'funded';
      amount = message?.value.toString() ?? null;
    }
  } catch (error) {
    status = 'unverified';
    console.error('[claim page]', row.address, String(error));
  }
  writes.push(
    db
      .prepare(`UPDATE claim_pages SET generation=?,state=?,status=?,amount=?,measured=?,review=?,rate=?
 WHERE address=? AND (measured IS NULL OR measured<=?)`)
      .bind(generation?.toString() ?? null, hash, status, amount, time, time + 3600, rate.since, row.address, time),
  );
  await db.batch(writes);
  return true;
}
