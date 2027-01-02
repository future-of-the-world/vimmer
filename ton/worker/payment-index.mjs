import { Address, Cell } from '@ton/core';
import { readContentTree, submission } from '../protocol/drawing-validator.mjs';

const raw = a => Address.parse(a).toRawString();
const body = m => Cell.fromBase64(m.message_content.body);
const logicTime = m => BigInt(m.created_lt).toString().padStart(20, '0');
const final = tx => !tx.emulated && [2, 'finalized'].includes(tx.finality);

function decodeQuote(msg, pricing, config, drawingId) {
  const payer = raw(msg.source);
  const cell = body(msg),
    q = cell.beginParse();
  if (q.loadUint(32) !== 0x514d494e || raw(msg.destination) !== pricing || msg.bounced) return;
  const token = q.loadUintBig(128),
    controller = q.loadAddress(),
    route = q.loadUintBig(64),
    revision = q.loadUintBig(64);
  if (
    !token ||
    !config.mintPolicies.some(p => raw(p.controller) === controller.toRawString() && raw(p.pricing) === pricing)
  )
    return;
  const draft = q.loadRef().beginParse();
  const template = draft.remainingBits === 256 ? draft.loadUintBig(256) : undefined;
  const handle = draft.loadRef().beginParse().loadStringTail();
  const drawing = draft.loadRef().beginParse();
  const id = drawing.loadUintBig(256),
    bytes = readContentTree(drawing.loadRef());
  const key = Buffer.from(drawingId(bytes)).toString('hex');
  if (
    BigInt('0x' + key) !== id ||
    !submission(bytes, controller, { id, handle, route, revision, template, token }).hash().equals(cell.hash())
  )
    return;
  return {
    payer,
    controller: controller.toRawString(),
    pricing,
    id: key,
    token: token.toString(16),
    handle,
    bytes: bytes.toString('base64'),
    validUntil: Number(msg.created_at) + 300,
    amount: msg.value,
  };
}

function acceptedPrice(m, quote) {
  const root = body(m).beginParse();
  if (
    root.loadUint(32) !== 0x504d494e ||
    root.loadUintBig(128).toString(16) !== quote.token ||
    root.loadAddress().toRawString() !== quote.payer ||
    raw(m.destination) !== quote.controller
  )
    throw Error('Wrong payment route');
  const terms = root.loadRef().beginParse();
  if (terms.loadUint(32) !== 0x50524943 || terms.loadAddress().toRawString() !== quote.payer)
    throw Error('Wrong priced payment');
  terms.loadAddress();
  return String(terms.loadCoins());
}

// Called only for the final transactions accepted by the activity chain reader.
// Controller and Pricing streams can arrive in either order, including on replay.
export async function indexPayments(db, config, drawingId, role, account, txs) {
  const writes = [],
    ids = [];
  if (!config.mintPolicies?.some(p => raw(p[role]) === account)) return;
  for (const tx of txs) {
    if (!final(tx) || tx.description.aborted || raw(tx.account) !== account) continue;
    const input = tx.in_msg;
    if (role === 'pricing' && input?.opcode === '0x514d494e') {
      let q;
      // Arbitrary unrelated callers can send malformed input to Pricing.
      try {
        q = decodeQuote(input, account, config, drawingId);
      } catch {
        continue;
      }
      if (!q) continue;
      ids.push(q.id);
      const priced = tx.out_msgs.find(m => m.opcode === '0x504d494e');
      const price = priced ? acceptedPrice(priced, q) : null;
      writes.push(
        db
          .prepare(
            'INSERT OR IGNORE INTO payment_quotes(message,payer,token,id,controller,pricing,handle,lt,price,recovery) VALUES(?,?,?,?,?,?,?,?,?,?)',
          )
          .bind(
            input.hash,
            q.payer,
            q.token,
            q.id,
            q.controller,
            account,
            q.handle,
            logicTime(input),
            price,
            JSON.stringify({ ...q, price }),
          ),
      );
    }
    for (const m of tx.out_msgs) {
      const kind = { '0x4d464149': 'declined', '0x52454a32': 'refunded', '0x4d444f4e': 'minted' }[m.opcode];
      if (!kind || (kind === 'declined') !== (role === 'pricing') || m.bounced || raw(m.source) !== account) continue;
      const s = body(m).beginParse();
      if (s.loadUint(32) !== Number(m.opcode)) throw Error('Receipt opcode mismatch');
      if (kind === 'refunded') s.skip(32);
      const token = s.loadUintBig(128).toString(16);
      const id = kind === 'minted' ? s.loadUintBig(256).toString(16).padStart(64, '0') : null;
      s.endParse();
      writes.push(
        db
          .prepare(
            'INSERT OR IGNORE INTO payment_receipts(message,payer,token,issuer,lt,kind,id,amount) VALUES(?,?,?,?,?,?,?,?)',
          )
          .bind(m.hash, raw(m.destination), token, account, logicTime(m), kind, id, m.value),
      );
    }
  }
  await commitPayments(db, writes, ids);
}

// Any of the three events can arrive last. Do not collapse refunds,
// unresolved or ambiguous payments. Deletes name exact immutable messages.
export function saleWrites(ids) {
  if (!ids.length) return [];
  const keys = JSON.stringify([...new Set(ids)]);
  return [
    [
      `INSERT OR IGNORE INTO published_sales(payer,token,id,quote,receipt)
 SELECT q.payer,q.token,unhex(q.id),q.message,r.message FROM payment_receipts r
 JOIN payment_quotes q ON q.payer=r.payer AND q.token=r.token AND q.id=r.id
 JOIN registered_items i ON i.id=r.id AND i.owner IS NOT NULL AND i.registered_lt<=r.lt
 WHERE r.kind='minted' AND r.delivered=1 AND r.id IN (SELECT value FROM json_each(?))
 AND q.controller=r.issuer AND q.price IS NOT NULL AND q.lt<r.lt
 AND NOT EXISTS(SELECT 1 FROM payment_quotes o WHERE o.payer=q.payer AND o.token=q.token AND o.message<>q.message)
 AND NOT EXISTS(SELECT 1 FROM payment_receipts o WHERE o.payer=q.payer AND o.token=q.token AND o.message<>r.message)`,
      [keys],
    ],
    [
      `DELETE FROM payment_quotes WHERE message IN (
 SELECT s.quote FROM payment_receipts r JOIN published_sales s ON s.receipt=r.message
 WHERE r.kind='minted' AND r.delivered=1 AND r.id IN (SELECT value FROM json_each(?)))`,
      [keys],
    ],
    [
      `DELETE FROM payment_receipts WHERE kind='minted' AND delivered=1 AND id IN (SELECT value FROM json_each(?))
 AND EXISTS(SELECT 1 FROM published_sales s WHERE s.receipt=payment_receipts.message)`,
      [keys],
    ],
  ];
}

// Match the actual incoming message to the already verified outbound receipt.
// A wallet address, token or provider delivery hint alone cannot settle an attempt.
export function deliveredReceipt(row, tx) {
  const m = tx?.in_msg;
  return (
    !!m &&
    final(tx) &&
    tx.description?.aborted === false &&
    m.bounced === false &&
    m.hash === row.message &&
    raw(tx.account) === row.payer &&
    raw(m.destination) === row.payer &&
    raw(m.source) === row.issuer &&
    m.value === row.amount &&
    logicTime(m) === row.lt
  );
}

async function commitPayments(db, writes, ids) {
  for (const [sql, args] of saleWrites(ids)) writes.push(db.prepare(sql).bind(...args));
  if (writes.length) await db.batch(writes);
}

async function confirmDeliveries(db, proofs) {
  const writes = [];
  for (const { row, tx } of proofs) {
    if (!deliveredReceipt(row, tx)) throw Error('Invalid receipt delivery');
    writes.push(
      db
        .prepare(`UPDATE payment_receipts SET delivered=1 WHERE delivered=0
      AND message=? AND payer=? AND issuer=? AND lt=? AND amount=?`)
        .bind(row.message, row.payer, row.issuer, row.lt, row.amount),
    );
  }
  await commitPayments(db, writes, proofs.map(p => p.row.id).filter(Boolean));
}

// Bounded multi-account reads. Busy wallets can crowd a receipt out of the
// window; use an exact message lookup on retry instead of advancing past it.
export async function verifyDeliveries(db, index) {
  const { results } = await db
    .prepare(`SELECT message,payer,issuer,lt,amount,checked,id FROM payment_receipts
   WHERE delivered=0 AND checked<unixepoch()-15 ORDER BY checked,rowid LIMIT 100`)
    .all();
  if (!results.length) return 0;
  const params = new URLSearchParams({
    sort: 'asc',
    start_lt: String(BigInt(results.map(r => r.lt).sort()[0])),
    limit: '500',
  });
  for (const address of new Set(results.map(r => r.payer))) params.append('account', address);
  const { transactions } = JSON.parse(await index('transactions', params));
  const candidates = new Map(transactions.map(tx => [tx.in_msg?.hash, tx]));
  const proofs = [];
  const missing = [];
  for (const row of results) {
    const tx = candidates.get(row.message);
    if (deliveredReceipt(row, tx)) proofs.push({ row, tx });
    else if (row.checked) missing.push(row);
  }
  // Limit fallback work per pass. Keep a missing/aborted payment pending.
  for (const row of missing.slice(0, 2)) {
    const { transactions: inbound } = JSON.parse(
      await index('transactionsByMessage', new URLSearchParams({ msg_hash: row.message, direction: 'in' })),
    );
    const tx = inbound.find(t => deliveredReceipt(row, t));
    if (tx) proofs.push({ row, tx });
  }
  if (proofs.length) await confirmDeliveries(db, proofs);
  // Keep exact-lookup candidates behind the rest of the batch on the next
  // pass. An unavailable wallet must not monopolize both fallback slots.
  const tried = missing.slice(0, 2).map(r => r.message);
  await db
    .prepare(`UPDATE payment_receipts SET checked=unixepoch()+
    (message IN (SELECT value FROM json_each(?))) WHERE delivered=0
    AND message IN (SELECT value FROM json_each(?))`)
    .bind(JSON.stringify(tried), JSON.stringify(results.map(r => r.message)))
    .run();
  return results.length;
}
