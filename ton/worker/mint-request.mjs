import { validName } from '../protocol/client.mjs';
import { verifiedMintTerms } from '../protocol/mint-policy.mjs';
import { drawingKey } from './drawing-store.mjs';

const reply = value => Response.json(value, { headers: { 'Cache-Control': 'no-store' } });
const invalid = () => new Response(null, { status: 400 });

// Only the synchronizer can provide payment evidence. A caller cannot supply a
// destination, expected refund amount or an alternative issued drawing.
async function outcome(db, payer, token) {
  const { results } = await db
    .prepare(`SELECT q.id,q.price,r.kind,r.amount,r.id AS issued,r.delivered,
      EXISTS(SELECT 1 FROM registered_items WHERE id=q.id AND owner IS NOT NULL AND registered_lt<=r.lt) AS published,
      EXISTS(SELECT 1 FROM registered_items WHERE name=q.handle AND id<>q.id AND registered_lt<=r.lt) AS taken
    FROM payment_quotes q LEFT JOIN payment_receipts r ON r.payer=q.payer AND r.token=q.token AND r.lt>q.lt
      AND r.issuer=CASE r.kind WHEN 'declined' THEN q.pricing ELSE q.controller END
    WHERE q.payer=? AND q.token=? LIMIT 2`)
    .bind(payer, token)
    .all();
  if (!results.length) return null;
  if (results.length !== 1) throw Error('Ambiguous payment token');
  const { id, price, kind, amount, issued, delivered, published, taken } = results[0];
  const pending = { id, state: 'submitted' };
  if (!delivered) return pending;
  if (kind === 'minted')
    return published && issued === id && price != null ? { id, state: 'minted', item: true } : pending;
  if (kind === 'declined') return { id, state: 'declined', item: !!published };
  if (kind !== 'refunded' || price == null || amount !== price) return pending;
  return { id, state: published ? 'drawing' : taken ? 'name' : 'refunded', item: !!published };
}

export async function mintRequest(config, db, body) {
  const { operation, id, handle, payer, token } = body ?? {};
  if (operation === 'review') {
    if (!drawingKey(id) || !validName(handle)) return reply({ mintCode: 'INVALID_NAME' });
    const row = await db
      .prepare(`SELECT s.observed,s.data,
       EXISTS(SELECT 1 FROM registered_items WHERE id=?) AS claimed,
       EXISTS(SELECT 1 FROM registered_items WHERE name=?) AS taken
       FROM live_status s WHERE s.collection=?`)
      .bind(id, handle, config.network + ':' + config.vimmersAddress)
      .first();
    if (!row) return reply({ mintCode: 'MINT_PAUSED' });
    if (row.claimed) return reply({ mintCode: 'DRAWING_CLAIMED' });
    if (row.taken) return reply({ mintCode: 'NAME_CLAIMED' });
    const snapshot = JSON.parse(row.data);
    try {
      verifiedMintTerms(config, snapshot, row.observed);
    } catch {
      return reply({ mintCode: 'MINT_PAUSED' });
    }
    return reply({ observed: row.observed, snapshot });
  }
  if (typeof payer !== 'string' || !/^-?\d:[0-9a-f]{64}$/.test(payer)) return invalid();
  if (operation === 'recover') {
    const { results } = await db
      .prepare(`SELECT recovery FROM payment_quotes q WHERE payer=? AND recovery IS NOT NULL AND NOT EXISTS
      (SELECT 1 FROM payment_receipts r WHERE r.payer=q.payer AND r.token=q.token AND r.id=q.id
      AND r.issuer=q.controller AND r.kind='minted' AND r.delivered=1 AND r.lt>q.lt)
      ORDER BY lt DESC LIMIT 16`)
      .bind(payer)
      .all();
    return reply(results.map(row => JSON.parse(row.recovery)));
  }
  if (operation === 'outcome' && typeof token === 'string' && /^[a-f0-9]{1,32}$/.test(token))
    return reply(await outcome(db, payer, token));
  return invalid();
}
