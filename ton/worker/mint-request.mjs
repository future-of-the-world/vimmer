import { createReader } from '../chain/vimmers-reader.mjs';
import { validName } from '../protocol/client.mjs';
import { database, drawingKey } from './drawing-store.mjs';
import { drawingId } from './drawing-renderer.mjs';

const reply = value =>
  new Response(
    JSON.stringify(value, (_, v) => (typeof v === 'bigint' ? String(v) : v)),
    { headers: { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' } },
  );
const invalid = () => new Response(null, { status: 400 });
const account = value => typeof value === 'string' && /^-?\d:[a-f0-9]{64}$/.test(value);

// No general proxy: only the protocol reader can choose a getter, account
// route or history cursor. The browser independently replays the mint checks.
export async function mintRequest(config, env, fetcher, body, engine) {
  const { operation, id, handle, payer, token, controller, pricing, price } = body ?? {};
  const responses = [];
  const reader = createReader(config, {
    drawingId,
    engine,
    ledger: database(env.DB),
    wait: async () => {},
    lookup: async key =>
      !!(await env.DB.prepare('SELECT 1 FROM registered_items WHERE id=? AND owner IS NOT NULL')
        .bind(key.toString(16).padStart(64, '0'))
        .first()),
    fetcher: async (url, options) => {
      const response = await fetcher(url, options);
      if (operation === 'review' && response.ok) {
        const value = await response.json();
        responses.push({ url, body: options.body, value });
        return Response.json(value);
      }
      return response;
    },
  });
  if (operation === 'review') {
    if (!drawingKey(id) || !validName(handle)) return reply({ mintCode: 'INVALID_NAME' });
    try {
      await reader.reviewMint(BigInt('0x' + id), handle);
    } catch (error) {
      if (error.mintCode) return reply({ mintCode: error.mintCode });
      throw error;
    }
    return reply({ responses });
  }
  if (!account(payer)) return invalid();
  if (operation === 'recover') {
    const attempts = await reader.discoverMints(payer);
    return reply(attempts.map(a => ({ ...a, bytes: Buffer.from(a.bytes).toString('base64') })));
  }
  if (
    operation === 'outcome' &&
    drawingKey(id) &&
    account(controller) &&
    account(pricing) &&
    typeof token === 'string' &&
    /^[a-f0-9]{1,32}$/.test(token) &&
    (price == null || /^\d{1,40}$/.test(price))
  ) {
    return reply(await reader.mintOutcome(BigInt('0x' + id), { payer, token, controller, pricing, price }));
  }
  return invalid();
}
