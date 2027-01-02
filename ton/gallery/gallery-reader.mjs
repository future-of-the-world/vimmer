import { Address, Cell, contractAddress } from '@ton/core';
import { identity } from '../protocol/drawing-item.mjs';
import { validName } from '../protocol/client.mjs';
import origins from '../../deploy/origins.json' with { type: 'json' };
import { verifiedMintTerms } from '../protocol/mint-policy.mjs';
import { createReader } from '../chain/vimmers-reader.mjs';

const hex = id => id.toString(16).padStart(64, '0');
const post = body => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });

// No browser RPC fallback. The wallet still signs a locally built message,
// after checking the synchronized terms against the embedded release.
export function galleryReader(config, drawingId, fetcher = fetch, validatorPlan) {
  const format = a => a.toString({ testOnly: config.network === 'testnet', bounceable: false });
  const collection = Address.parse(config.vimmersAddress),
    address = format(collection);
  const code = Cell.fromBase64(config.initializer);
  if (code.hash().toString('hex') !== config.mintCode.initializer) throw Error('Wrong initializer');
  async function api(path, options = {}) {
    const response = await fetcher('/api/' + path, {
      credentials: 'omit',
      redirect: 'error',
      cache: 'no-store',
      ...options,
      signal: AbortSignal.any([AbortSignal.timeout(60000), ...(options.signal ? [options.signal] : [])]),
    });
    if (!response.ok) throw Error('Gallery HTTP ' + response.status);
    return response.json();
  }
  function metadata({ id, handle, owner, address, stale, lt }) {
    if (!/^[0-9a-f]{64}$/.test(id) || !validName(handle)) throw Error('Invalid drawing metadata');
    const item = contractAddress(0, { code, data: identity(collection, BigInt('0x' + id), config.directory) });
    if (!item.equals(Address.parse(address))) throw Error('Unexpected item address');
    const wallet = Address.parse(owner);
    return {
      id,
      handle,
      address: format(item),
      owner: format(wallet),
      ownerKey: wallet.toRawString(),
      stale: !!stale,
      lt,
    };
  }
  const matches = (bytes, id) => {
    try {
      return bytes instanceof Uint8Array && Buffer.from(drawingId(bytes)).toString('hex') === id;
    } catch {
      return false;
    }
  };
  async function drawings(items, cache, signal) {
    const output = [];
    for (let i = 0; i < items.length; i += 6) {
      const rows = await Promise.all(
        items.slice(i, i + 6).map(async item => {
          const key = [config.network, address, item.address, item.id];
          let bytes = await cache?.get(key).catch(() => undefined);
          if (!matches(bytes, item.id)) {
            const response = await fetcher(origins[config.network].preview + '/' + item.id + '.vma', {
              credentials: 'omit',
              redirect: 'error',
              signal: AbortSignal.any([AbortSignal.timeout(30000), ...(signal ? [signal] : [])]),
            });
            if (!response.ok) throw Error('Drawing HTTP ' + response.status);
            bytes = new Uint8Array(await response.arrayBuffer());
            if (!matches(bytes, item.id)) throw Error('Invalid drawing geometry');
            await cache?.put(key, bytes).catch(() => {});
          }
          return { ...item, bytes };
        }),
      );
      output.push(...rows);
    }
    return output;
  }
  // Coalesce concurrent drafts per wallet. Each caller still validates its
  // own drawing and resolves the Item independently of any other attempt.
  const waiting = new Map(),
    nextCheck = new Map();
  function readOutcome(payer, token) {
    return new Promise((resolve, reject) => {
      let queue = waiting.get(payer);
      if (!queue) {
        queue = [];
        waiting.set(payer, queue);
        setTimeout(
          async () => {
            waiting.delete(payer);
            nextCheck.set(payer, Date.now() + 10000);
            for (let i = 0; i < queue.length; i += 16) {
              const group = queue.slice(i, i + 16);
              try {
                const result = await api(
                  'mint',
                  post({ operation: 'outcomes', payer, tokens: group.map(q => q.token) }),
                );
                if (!Array.isArray(result) || result.length !== group.length) throw Error('Invalid payment batch');
                for (const [n, q] of group.entries()) q.resolve(result[n]);
              } catch (error) {
                for (const q of group) q.reject(error);
              }
            }
          },
          Math.max(100, (nextCheck.get(payer) ?? 0) - Date.now()),
        );
      }
      queue.push({ token, resolve, reject });
    });
  }
  async function confirmedMint(id) {
    const { rows } = await api('gallery?id=' + hex(id));
    return rows.length ? (await drawings(rows.map(metadata)))[0] : null;
  }
  async function prepareMint(bytes, handle, work, attempt) {
    const id = Buffer.from(drawingId(bytes)).toString('hex');
    const { snapshot, observed, mintCode } = await api('mint', post({ operation: 'review', id, handle }));
    if (mintCode) throw Object.assign(Error('Mint preflight failed'), { mintCode });
    const synchronizedTerms = verifiedMintTerms(config, snapshot, observed);
    const prepared = await createReader(config, {
      drawingId,
      validatorPlan,
      synchronizedTerms,
      fetcher: () => {
        throw Error('Unexpected browser RPC');
      },
    }).prepareMint(bytes, handle, work, attempt);
    return { ...prepared, expiresAt: (observed + 30) * 1000 };
  }
  return {
    address,
    network: config.network,
    drawings,
    confirmedMint,
    prepareMint,
    async page(offset = 0, owner) {
      const params = new URLSearchParams({ offset });
      if (owner) params.set('owner', owner);
      const { rows, more, ownersCheckedSince } = await api('gallery?' + params);
      const items = rows.map(metadata);
      if (owner && items.some(item => item.ownerKey !== owner)) throw Error('Unexpected ownership');
      return { items, ownersCheckedSince, offset: offset + items.length, done: !more };
    },
    async search(q, after, cache, signal) {
      const params = new URLSearchParams({ q, limit: after ? 100 : 50 });
      if (after) params.set('after', after);
      const { rows, more } = await api('search?' + params, { signal });
      return { items: await drawings(rows.map(metadata), cache, signal), after: more ? rows.at(-1).name : null };
    },
    notifyMint: id => api('mint', post({ operation: 'hint', id })),
    async discoverMints(payer) {
      const attempts = await api('mint', post({ operation: 'recover', payer }));
      return attempts.map(a => {
        const bytes = Uint8Array.from(Buffer.from(a.bytes, 'base64'));
        if (!matches(bytes, a.id)) throw Error('Invalid recovered drawing');
        return { ...a, bytes };
      });
    },
    async mintOutcome(id, { payer, token }) {
      const outcome = await readOutcome(payer, token);
      if (outcome && outcome.id !== hex(id)) throw Error('Payment drawing mismatch');
      if (outcome?.item) {
        outcome.item = await confirmedMint(id);
        if (!outcome.item) return { state: 'submitted' };
      }
      return outcome;
    },
  };
}
