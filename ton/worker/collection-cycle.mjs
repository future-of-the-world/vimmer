import { Address } from '@ton/core';

// Never accept the transfer index's owner as authoritative. Queue the Item
// until its own verified account reaches the transfer's logical time.
export async function transfers(db, index, collection) {
  const prior = await db.prepare('SELECT lt,page FROM transfer_sync').first();
  const limit = 64;
  const params = new URLSearchParams({
    collection_address: collection,
    sort: 'asc',
    start_lt: prior?.lt ?? '0',
    offset: String(prior?.page ?? 0),
    limit: String(limit),
  });
  const { nft_transfers: rows } = JSON.parse(await index('nft/transfers', params));
  if (!rows.length) return false;
  let lt = prior?.lt ?? '0',
    page = prior?.page ?? 0;
  const writes = [];
  for (const row of rows) {
    if (Address.parse(row.nft_collection).toRawString() !== collection || BigInt(row.transaction_lt) < BigInt(lt))
      throw Error('Invalid transfer page');
    if (lt !== row.transaction_lt) {
      lt = row.transaction_lt;
      page = 0;
    }
    page++;
    if (row.transaction_aborted) continue;
    const target = Address.parse(row.nft_address).toRawString();
    writes.push(
      db
        .prepare(`INSERT INTO owner_checks(id,lt,requested) SELECT id,?,unixepoch() FROM registered_items
      WHERE address=? AND lt<? ON CONFLICT(id) DO UPDATE SET lt=max(lt,excluded.lt)`)
        .bind(lt.padStart(20, '0'), target, lt.padStart(20, '0')),
    );
  }
  writes.push(db.prepare('INSERT OR REPLACE INTO transfer_sync VALUES(1,?,?)').bind(lt, page));
  await db.batch(writes);
  return rows.length === limit;
}

export async function runCycle(config, db, io, engine, hints, start) {
  const report = (stage, error) => console.error('[' + stage + ']', String(error));
  let backlog = true;
  const now = Math.floor(Date.now() / 1000);
  const sweep = await db.prepare('SELECT due FROM reconciliation').first();
  const reconcile = !sweep || now >= sweep.due;
  let previous;
  for (let n = 0; n < 6; n++) {
    if (backlog)
      backlog = await transfers(db, io.index, config.vimmersAddress).catch(e => {
        report('transfers', e);
        return false;
      });
    await engine.synchronize_collection(
      io,
      JSON.stringify({ ...config, reconcile: reconcile && n === 0 }),
      Math.floor(Date.now() / 1000),
      '',
      JSON.stringify(n ? [] : hints),
    );
    if (n === 0 && reconcile) {
      const { count } = await db.prepare('SELECT count(*) AS count FROM registered_items').first();
      // Leave space for transfers, new registrations and hints.
      const delay = Math.max(5, Math.floor(86400 / Math.max(1, Math.ceil(count / 64))) - 5);
      await db
        .prepare('INSERT OR REPLACE INTO reconciliation VALUES(1,?)')
        .bind(now + delay)
        .run();
    }
    if (Date.now() - start >= 12000) break;
    const row = await db
      .prepare(`SELECT lt,lt=head_lt AS caught,
      (SELECT id FROM registered_items WHERE owner IS NULL ORDER BY id LIMIT 1) AS pending FROM collection_sync`)
      .first();
    const progress = row.lt + ':' + row.pending;
    if (!backlog && ((row.caught && !row.pending) || progress === previous)) break;
    previous = progress;
  }
  await io.activity().catch(e => report('activity', e));
  await io.deliveries().catch(e => report('receipts', e));
  await io.maintenance().catch(e => report('storage', e));
}
