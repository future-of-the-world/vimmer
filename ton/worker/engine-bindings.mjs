import { indexPayments, verifyDeliveries } from './payment-index.mjs';
import { Address } from '@ton/core';
import { reviewClaimPages } from './claim-review.mjs';
import { backupState, reviewStorage } from './storage-review.mjs';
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

export function engineBindings(config, { DB, MONITOR, DRAWINGS }, fetcher, engine, drawingId, render) {
  const { origin } = tonNetwork(config.network);
  const storage = database(DB);
  async function index(path, params) {
    const response = await fetcher(origin + '/api/v3/' + path + '?' + params);
    if (!response.ok) throw Error(path + ' HTTP ' + response.status);
    const text = await response.text();
    if (text.length > 32 * 1024 * 1024) throw Error('Oversized index response');
    return text;
  }
  const pages = new Map();
  async function history(account, lt) {
    const key = account.toLowerCase() + ':' + lt;
    if (!pages.has(key)) {
      const params = new URLSearchParams({ account, start_lt: String(BigInt(lt) + 1n), sort: 'asc', limit: '32' });
      if (pages.size >= 4) pages.delete(pages.keys().next().value);
      pages.set(key, await index('transactions', params));
    }
    return pages.get(key);
  }
  let pinned, primary;
  // V3 lacks storage counters and worker deployment details. Pin these
  // supplementary reads to one block only when Rust asks for them.
  const reference = () => (pinned ??= monitor(config.network, { engine, fetcher, wait: async () => {} }));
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
    async maintenance() {
      if (config.directory?.storageVersion === 1)
        await reviewClaimPages(DB, DRAWINGS, reference, config.directory).catch(e =>
          console.error('[claim storage]', String(e)),
        );
      await reviewStorage(DB, DRAWINGS, reference);
    },
    deliveries: () => verifyDeliveries(DB, index),
    async invoke(op, raw) {
      const args = JSON.parse(raw);
      switch (op) {
        case 'fingerprints':
        case 'accounts': {
          const params = new URLSearchParams({ include_boc: String(op === 'accounts') });
          for (const address of args) params.append('address', address);
          return index('accountStates', params);
        }
        case 'history':
          // Discovery retries must not reuse a rejected or truncated page.
          pages.delete(args[0].toLowerCase() + ':' + String(BigInt(args[1]) - 1n));
          return history(args[0], String(BigInt(args[1]) - 1n));
        case 'backup':
          await backupState(DRAWINGS, ...args);
          return '';
        case 'publish': {
          const [id, encoded] = args;
          const bytes = Buffer.from(encoded, 'base64');
          const put = async (ext, type, value) => {
            const key = id + '.' + ext;
            const saved = await DRAWINGS.put(key, value, {
              onlyIf: new Headers({ 'If-None-Match': '*' }),
              httpMetadata: { contentType: type, cacheControl: 'public, max-age=31536000, immutable, no-transform' },
            });
            // A retry after a failed D1 commit must not replace an immutable object.
            if (!saved) {
              const old = await DRAWINGS.get(key);
              if (!old || !Buffer.from(await old.arrayBuffer()).equals(Buffer.from(value)))
                throw Error('Conflicting drawing: ' + key);
            }
          };
          await put('vma', 'application/octet-stream', bytes);
          await put('webp', 'image/webp', render(bytes));
          return '';
        }
        case 'query':
          return storage.query(args);
        case 'commit':
          return storage.batch(args);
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
