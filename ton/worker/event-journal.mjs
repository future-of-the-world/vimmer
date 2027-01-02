import { backupState } from './storage-review.mjs';
import { compactSales, confirmDeliveries, indexPayments } from './payment-index.mjs';

const digestOf = async bytes => Buffer.from(await crypto.subtle.digest('SHA-256', bytes)).toString('hex');
const key = (scope, digest) => 'events/v1/' + scope + '/' + digest + '.json';
const bindings = { payments: 'PAYMENTS', publication: 'PUBLICATION' };

// Never put wallet history in the CDN bucket. The pointer is both the
// idempotency key and the integrity check for the private event payload.
export async function retain(env, scope, lane, records) {
  const bytes = new TextEncoder().encode(JSON.stringify({ scope, lane, records }));
  const digest = await digestOf(bytes);
  const path = key(scope, digest);
  const saved = await env.EVENTS.put(path, bytes, { onlyIf: new Headers({ 'If-None-Match': '*' }) });
  if (!saved) {
    const prior = await env.EVENTS.get(path);
    if (!prior || (await digestOf(await prior.arrayBuffer())) !== digest) throw Error('Journal conflict');
  }
  return digest;
}
const enqueue = (digest, lane) => [
  'INSERT OR IGNORE INTO event_outbox(digest,lane) VALUES(unhex(?),?)',
  [digest, lane],
];

// Persist the pointer before the independent activity cursor can advance.
// Replaying across either commit is safe: payment messages are unique in D1.
export async function recordPayments(env, scope, records) {
  const digest = await retain(env, scope, 'payments', records);
  const [sql, args] = enqueue(digest, 'payments');
  await env.DB.prepare(sql)
    .bind(...args)
    .run();
}

// Publication tasks and their registration checkpoint commit together. Bound
// memory for large drawings and the amount of work retried on a failed upload.
export function publications(env, scope) {
  let pending = [],
    size = 0;
  const writes = [];
  async function flush() {
    if (!pending.length) return;
    const digest = await retain(env, scope, 'publication', pending);
    writes.push(enqueue(digest, 'publication'));
    writes.push([
      'INSERT OR REPLACE INTO publishing(id,digest) SELECT value,unhex(?) FROM json_each(?)',
      [digest, JSON.stringify(pending.map(r => r.id))],
    ]);
    pending = [];
    size = 0;
  }
  return {
    async stage(row) {
      pending.push(row);
      size += row.boc.length + (row.art?.length ?? 0);
      if (pending.length >= 12 || size >= 512 * 1024) await flush();
    },
    async commit(args) {
      await flush();
      return [...args, ...writes.splice(0)];
    },
  };
}

// A crashed producer, failed send or exhausted queue retry leaves the job
// eligible for redelivery. Acknowledge in D1 only after all side effects.
export async function dispatch(env, lane) {
  const { results } = await env.DB.prepare(
    'SELECT lower(hex(digest)) AS digest FROM event_outbox WHERE lane=? AND due<=unixepoch() ORDER BY due LIMIT 100',
  )
    .bind(lane)
    .all();
  if (!results.length) return;
  await env[bindings[lane]].sendBatch(results.map(({ digest }) => ({ body: { digest, lane } })));
  await env.DB.prepare(
    'UPDATE event_outbox SET due=unixepoch()+120 WHERE lane=? AND digest IN (SELECT unhex(value) FROM json_each(?))',
  )
    .bind(lane, JSON.stringify(results.map(r => r.digest)))
    .run();
}

export async function publishFiles(bucket, render, id, encoded) {
  const bytes = Buffer.from(encoded, 'base64');
  const put = async (ext, type, value) => {
    const name = id + '.' + ext;
    const saved = await bucket.put(name, value, {
      onlyIf: new Headers({ 'If-None-Match': '*' }),
      httpMetadata: { contentType: type, cacheControl: 'public, max-age=31536000, immutable, no-transform' },
    });
    if (!saved) {
      const old = await bucket.get(name);
      if (!old || !Buffer.from(await old.arrayBuffer()).equals(Buffer.from(value)))
        throw Error('Conflicting drawing: ' + name);
    }
  };
  await put('vma', 'application/octet-stream', bytes);
  await put('webp', 'image/webp', render(bytes));
}

async function publish(env, records, digest, drawingId, render) {
  const writes = [];
  for (const r of records) {
    if (r.art !== null) {
      if (Buffer.from(drawingId(Buffer.from(r.art, 'base64'))).toString('hex') !== r.id)
        throw Error('Wrong publication geometry');
      await publishFiles(env.DRAWINGS, render, r.id, r.art);
    }
    await backupState(env.DRAWINGS, r.state, r.boc);
    writes.push(
      env.DB.prepare(`UPDATE registered_items SET name=?,owner=?,address=?,lt=?,hash=?,stale=0
      WHERE id=? AND (lt IS NULL OR lt<?)`).bind(r.name, r.owner, r.address, r.lt, r.hash, r.id, r.lt),
    );
    writes.push(
      env.DB.prepare(`INSERT INTO item_rent(id,lt,state)
     SELECT id,lt,? FROM registered_items WHERE id=? AND lt=? AND hash=?
     ON CONFLICT(id) DO UPDATE SET lt=excluded.lt,state=excluded.state,review=0,amount=NULL,status='pending'
     WHERE excluded.lt>item_rent.lt`).bind(r.state, r.id, r.lt, r.hash),
    );
  }
  writes.push(env.DB.prepare('DELETE FROM publishing WHERE digest=unhex(?)').bind(digest));
  return writes;
}

export async function consumeEvent(env, config, { digest, lane }, drawingId, render) {
  if (!Object.hasOwn(bindings, lane) || !/^[a-f0-9]{64}$/.test(digest)) throw Error('Invalid event pointer');
  if (!(await env.DB.prepare('SELECT 1 FROM event_outbox WHERE digest=unhex(?) AND lane=?').bind(digest, lane).first()))
    return;
  const scope = config.network + ':' + config.vimmersAddress;
  const object = await env.EVENTS.get(key(scope, digest));
  if (!object) throw Error('Missing event');
  const bytes = await object.arrayBuffer();
  if ((await digestOf(bytes)) !== digest) throw Error('Invalid journal digest');
  const event = JSON.parse(new TextDecoder().decode(bytes));
  if (event.scope !== scope || event.lane !== lane) throw Error('Wrong journal scope');
  const { records } = event;
  let ids;
  if (lane === 'publication') {
    await env.DB.batch(await publish(env, records, digest, drawingId, render));
    ids = records.map(r => r.id);
  } else if (records.proofs) {
    await confirmDeliveries(env.DB, records.proofs);
    ids = records.proofs.map(p => p.row.id).filter(Boolean);
  } else ids = await indexPayments(env.DB, config, drawingId, records.role, records.account, records.txs);
  await compactSales(env.DB, ids);
  await env.DB.prepare('DELETE FROM event_outbox WHERE digest=unhex(?) AND lane=?').bind(digest, lane).run();
}
