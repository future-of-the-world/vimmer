import { indexPayments, verifyDeliveries, saleWrites } from './payment-index.mjs';
import { Address } from '@ton/core';
import { reviewClaimPages } from './claim-review.mjs';
import { backupState, reviewStorage, reviewChanges, repriceStorage } from './storage-review.mjs';
import { monitor } from '../chain/collection-monitor.mjs';
import { database } from './drawing-store.mjs';
import { aggregate } from '../chain/activity.mjs';
import { tonNetwork } from '../protocol/network.mjs';

const encode = data => JSON.stringify(data, (_, v) => (typeof v === 'bigint' ? String(v) : v));

// Only the Durable Object has a provider. The same quota covers history,
// receipts and the pinned operational snapshot.
export function provider(config, apiKey, transport = fetch) {
  const { origin } = tonNetwork(config.network);
  let next = 0;
  return async (url, options = {}) => {
    const headers = new Headers(options.headers);
    if (apiKey && new URL(url).origin === origin) headers.set('X-API-Key', apiKey);
    for (let attempt = 0; ; attempt++) {
      const now = Date.now(),
        start = Math.max(next, now);
      if (start - now > 12000) throw Error('Provider busy');
      next = start + (apiKey ? 110 : 1100);
      if (start > now) await new Promise(resolve => setTimeout(resolve, start - now));
      const response = await transport(url, {
        ...options,
        headers,
        redirect: 'manual',
        signal: options.signal ?? AbortSignal.timeout(12000),
      });
      if (response.status !== 429 || attempt >= 2) return response;
      await response.body?.cancel();
      next = Math.max(next, Date.now() + 1500 * (attempt + 1));
    }
  };
}

async function publishFiles(bucket, render, id, encoded) {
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

export function engineBindings(config, { DB, MONITOR, DRAWINGS }, fetcher, engine, drawingId, render) {
  let anchor;
  const published = [];
  const bodies = new Map();
  let cachedBytes = 0;
  const { origin } = tonNetwork(config.network);
  const storage = database(DB);
  async function index(path, params) {
    const response = await fetcher(origin + '/api/v3/' + path + '?' + params);
    if (!response.ok) throw Error(path + ' HTTP ' + response.status);
    const text = await response.text();
    if (text.length > 32 * 1024 * 1024) throw Error('Oversized index response');
    return text;
  }
  async function accounts(addresses, body) {
    if (!addresses.length) return [];
    const params = new URLSearchParams({ include_boc: String(body) });
    for (const a of addresses) params.append('address', a);
    const text = await index('accountStates', params);
    if (body && text.length > 8 * 1024 * 1024) throw Error('Oversized account batch');
    const rows = JSON.parse(text).accounts;
    // Keep only this alarm's hydrated Items. Over-budget or missing bodies
    // use the ordinary durable review path rather than growing Worker memory.
    if (body && cachedBytes + text.length <= 8 * 1024 * 1024) {
      cachedBytes += text.length;
      for (const row of rows) {
        const address = Address.parse(row.address).toRawString();
        if (address !== config.vimmersAddress) bodies.set(address, row);
      }
    }
    return rows;
  }
  const pages = new Map();
  async function history(account, lt) {
    const key = account.toLowerCase() + ':' + lt;
    if (!pages.has(key)) {
      const params = new URLSearchParams({ account, start_lt: String(BigInt(lt) + 1n), sort: 'asc' });
      if (pages.size >= 2) pages.delete(pages.keys().next().value);
      for (let limit = 256; limit >= 1; limit /= 2) {
        params.set('limit', String(limit));
        const text = await index('transactions', params);
        if (text.length <= 4 * 1024 * 1024) {
          pages.set(key, text);
          break;
        }
        if (limit === 1) throw Error('Oversized transaction');
      }
    }
    return pages.get(key);
  }
  let pinned, primary;
  // V3 lacks storage counters and worker deployment details. Pin these
  // supplementary reads to one block only when Rust asks for them.
  const snapshot = () => monitor(config.network, { engine, fetcher, wait: async () => {} });
  const reference = () => (pinned ??= snapshot());
  async function archive(slot, data) {
    const snapshot = await reference();
    const scope = 'engine:' + config.network + ':' + config.vimmersAddress;
    await MONITOR.prepare('INSERT OR IGNORE INTO snapshots(scope,scheduled,observed,seqno,data) VALUES(?,?,?,?,?)')
      .bind(scope, slot, snapshot.block.time, snapshot.block.seqno, encode(data))
      .run();
  }
  async function activity() {
    const collection = config.network + ':' + config.vimmersAddress;
    const row = await DB.prepare('SELECT reference,data FROM live_status WHERE collection=?').bind(collection).first();
    if (!row) return;
    const scope = 'payments:' + collection;
    const saved = await MONITOR.prepare('SELECT state FROM activity WHERE scope=?').bind(scope).first();
    const state = saved && JSON.parse(saved.state);
    if (state?.complete && state.published?.through >= row.reference) return;
    // History and discovery share the same aligned transaction pages. Historical
    // routes need block-pinned reads only when they are actually encountered.
    const snapshot = {
      block: { time: row.reference },
      history: async (account, lt) => JSON.parse(await history(account, lt)),
      health: async (...args) => (await reference()).health(...args),
      getter: async (...args) => (await reference()).getter(...args),
    };
    await aggregate(engine, MONITOR, {
      scope,
      snapshot,
      report: { address: config.vimmersAddress, ...JSON.parse(row.data) },
      payments: (...args) => indexPayments(DB, config, drawingId, ...args),
    });
  }
  return {
    index,
    activity,
    async reviewChanges() {
      try {
        // A later catch-up pass can see transactions newer than the block
        // pinned for infrastructure. Refresh once without moving that anchor.
        let refreshed;
        await reviewChanges(DB, bodies, index, async latest => {
          const initial = await reference();
          if (latest <= initial.block.time) return initial;
          return (refreshed ??= snapshot());
        });
      } finally {
        bodies.clear();
        cachedBytes = 0;
      }
    },
    async maintenance() {
      // Bound provider use even when every deadline becomes due on repricing.
      // Keep the two schedules independent and share one pinned block.
      const sweep = async (limit, review) => {
        for (let i = 0; i < limit; i++) if (!(await review())) break;
      };
      await Promise.all([
        config.directory?.storageVersion === 1
          ? sweep(16, () => reviewClaimPages(DB, DRAWINGS, reference, config.directory)).catch(e =>
              console.error('[claim storage]', String(e)),
            )
          : null,
        repriceStorage(DB, reference).catch(e => console.error('[Item prices]', String(e))),
        sweep(4, () => reviewStorage(DB, DRAWINGS, reference)).catch(e => console.error('[item storage]', String(e))),
      ]);
    },
    deliveries: () => verifyDeliveries(DB, index),
    async invoke(op, raw) {
      const args = JSON.parse(raw);
      switch (op) {
        case 'fingerprints':
        case 'accounts': {
          if (op === 'fingerprints') published.length = 0;
          const root = config.directory?.controller;
          const body = op === 'accounts';
          if (!root || !args.includes(root)) return encode({ accounts: await accounts(args, body) });
          // The Controller can advance between two reads. Pin its body and
          // fingerprint together, not to different live index observations.
          if (op === 'fingerprints') {
            const q = new URLSearchParams({ include_boc: 'true', address: root });
            anchor = JSON.parse(await index('accountStates', q)).accounts.find(
              a => Address.parse(a.address).toRawString() === root,
            );
          }
          if (!anchor) throw Error('Missing registration controller');
          const rows = await accounts(
            args.filter(a => a !== root),
            body,
          );
          return encode({ accounts: [...rows, anchor] });
        }
        case 'history':
          // Discovery retries must not reuse a rejected or truncated page.
          pages.delete(args[0].toLowerCase() + ':' + String(BigInt(args[1]) - 1n));
          return history(args[0], String(BigInt(args[1]) - 1n));
        case 'files':
          await Promise.all(
            args.map(async ([id, art, state, boc]) => {
              if (art !== null) {
                await publishFiles(DRAWINGS, render, id, art);
                published.push(id);
              }
              await backupState(DRAWINGS, state, boc);
            }),
          );
          return '';
        case 'query':
          return storage.query(args);
        case 'commit':
          return storage.batch([...args, ...saleWrites(published.splice(0))]);
        case 'measure': {
          const [role, key, worker] = args;
          const details = {};
          const binding = worker
            ? { ...worker, parent: Address.parse(worker.parent), slot: Number(worker.slot) }
            : undefined;
          const health = await (await reference()).health(Address.parse(key), role, binding, details);
          if (role === 'validator' && !binding) primary = health;
          return encode({ health, ...details });
        }
        case 'block':
          return encode((await reference()).block);
        case 'reprice':
          return encode((await reference()).reprice(args[1]));
        case 'capacity':
          return encode(await (await reference()).capacity(Address.parse(args), primary));
        case 'warning':
          console.error('[status]', args);
          return '';
        case 'archive': {
          await archive(...args);
          return '';
        }
        default:
          throw Error('Unknown engine operation');
      }
    },
  };
}
