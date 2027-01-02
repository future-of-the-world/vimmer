import { Address } from '@ton/core';
import { serviceHashes, directoryHashes } from '../protocol/contract-releases.mjs';
import { database } from '../worker/drawing-store.mjs';

const encode = value => JSON.stringify(value, (_, v) => (typeof v === 'bigint' ? String(v) : v));

// The engine requests historical reads only against the pinned snapshot.
// D1 handles the guarded cursor and daily totals as one transaction.
export function aggregate(engine, db, { scope, snapshot, report, payments }) {
  const storage = database(db);
  const deadline = Date.now() + 480000;
  const io = {
    async invoke(op, raw) {
      const args = JSON.parse(raw);
      if (op === 'payments') {
        if (payments) await payments(...args);
        return '';
      }
      if (op === 'query') return storage.query(args);
      if (op === 'commit') return storage.batch(args);
      if (op === 'transactions')
        return encode(Date.now() >= deadline ? { transactions: [] } : await snapshot.history(...args));
      if (op === 'historical') {
        const [key, role, first] = args;
        const account = Address.parse(key);
        const info = await snapshot.health(account, role);
        if (role === 'controller' && first) {
          const terms = await snapshot.getter(account, 'get_config');
          info.pricing = terms[2].beginParse().loadAddress().toRawString();
          info.collection = terms[4].beginParse().loadAddress().toRawString();
        }
        return encode(info);
      }
      throw Error('Unexpected activity operation');
    },
  };
  const routed = report.health?.collection?.hash === directoryHashes.directory;
  const pins = routed ? { ...serviceHashes, collection: [directoryHashes.directory], directory: true } : serviceHashes;
  return engine.aggregate_activity(io, scope, snapshot.block.time, encode(report), encode(pins));
}
