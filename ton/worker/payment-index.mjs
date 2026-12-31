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
  const writes = [];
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
  if (writes.length) await db.batch(writes);
}

// Contract history proves emission, not delivery. Match the destination transaction
// before exposing a final outcome. Rotate unresolved receipts so none starve.
export async function verifyDeliveries(db, index) {
  const { results } = await db
    .prepare('SELECT message,payer FROM payment_receipts WHERE delivered=0 ORDER BY checked,rowid LIMIT 8')
    .all();
  if (!results.length) return;
  const params = new URLSearchParams();
  for (const row of results) params.append('msg_hash', row.message);
  const { messages } = JSON.parse(await index('messages', params));
  for (const row of results) {
    const m = messages.find(m => m.hash === row.message);
    let ok = false;
    if (m?.in_msg_tx_hash && m.out_msg_tx_hash) {
      const { transactions } = JSON.parse(await index('transactions', new URLSearchParams({ hash: m.in_msg_tx_hash })));
      const tx = transactions[0];
      ok =
        !!tx &&
        final(tx) &&
        tx.hash === m.in_msg_tx_hash &&
        tx.description.aborted === false &&
        raw(tx.account) === row.payer &&
        tx.in_msg?.hash === row.message &&
        !tx.in_msg.bounced;
    }
    await db
      .prepare('UPDATE payment_receipts SET checked=unixepoch(),delivered=? WHERE message=?')
      .bind(Number(ok), row.message)
      .run();
  }
}
