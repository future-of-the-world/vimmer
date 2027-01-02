import { Address, beginCell, Cell, contractAddress, Dictionary } from '@ton/core';
import { sha256_sync } from '@ton/crypto';
import { Buffer } from 'buffer';
import { identity } from '../protocol/drawing-item.mjs';
import { itemStorage } from '../protocol/mint-pricing.mjs';
import { registrationRecord } from '../protocol/registration-plan.mjs';
import { registryLookup } from '../protocol/collection-registry.mjs';
import { supportsReceipts } from '../protocol/contract-releases.mjs';
import { checkedCode, checkRoute } from '../protocol/verify-contracts.mjs';
import { walletMints } from '../protocol/mint-history.mjs';
import { canvasBudget, readContentTree, submission, validationAllowance } from '../protocol/drawing-validator.mjs';
import { collectionAddress, publicRpc, tonNetwork } from '../protocol/network.mjs';
import {
  acceptOfferBody,
  actionAllowance,
  cancelOfferBody,
  nameRule,
  offerAllowance,
  offerKey,
  offerStorage,
  placeOfferBody,
  validName,
} from '../protocol/client.mjs';

const noClaim = -1n;
// Only decode the ItemData layout compiled from contracts/nft/item.tolk.
// A different template can retain the getter ABI without retaining this layout.
const legacyItemCodeHash = 'qUtlbrpLaR0OSO5GT9bpTRsWmSVtVR6GYkWYwdVag5w=';
const maxId = (1n << 256n) - 1n;
const nameKey = BigInt(`0x${sha256_sync('name').toString('hex')}`);
const hexId = id => id.toString(16).padStart(64, '0');
const integer = (value, type) => {
  if (type !== 'num' || typeof value !== 'string') throw new Error('Expected a TON stack number');
  return value.startsWith('-') ? -BigInt(value.slice(1)) : BigInt(value);
};
const boc = (value, type) => {
  if (!['cell', 'slice'].includes(type) || typeof value?.bytes !== 'string' || value.bytes.length > 36_000) {
    throw new Error('Invalid TON stack cell');
  }
  return Cell.fromBase64(value.bytes);
};
const codecs = { num: integer, cell: boc, address: (value, type) => boc(value, type).beginParse().loadAddress() };
const stackValue = (stack, index, kind) => {
  const [type, value] = stack[index] ?? [];
  return codecs[kind](value, type);
};
const numberArg = n => ['num', n.toString()];
const cellArg = cell => ['tvm.Cell', cell.toBoc().toString('base64')];

// Same limits as the Vimmer validation policy; reject non-linear or non-byte-aligned data.
export function readDrawing(cell, capacity = 8192) {
  const bytes = new Uint8Array(capacity);
  let count = 0;
  let offset = 0;
  while (cell) {
    if (++count > Math.ceil(capacity / 127) + 1 || cell.isExotic) throw new Error('Invalid drawing cell chain');
    const slice = cell.beginParse();
    const length = slice.remainingBits / 8;
    if (!Number.isInteger(length) || !length || slice.remainingRefs > 1 || offset + length > bytes.length) {
      throw new Error('Invalid drawing cell');
    }
    bytes.set(slice.loadBuffer(length), offset);
    offset += length;
    cell = slice.remainingRefs ? slice.loadRef() : null;
  }
  return bytes.slice(0, offset);
}

function readName(content) {
  const data = content.beginParse();
  if (data.loadUint(8) !== 0) throw new Error('Expected on-chain drawing metadata');
  const field = data.loadDict(Dictionary.Keys.BigUint(256), Dictionary.Values.Cell()).get(nameKey);
  if (!field) throw new Error('Missing drawing name');
  const name = field.beginParse();
  if (
    name.loadUint(8) !== 0 ||
    name.remainingBits % 8 ||
    name.remainingBits < 8 ||
    name.remainingBits > 512 ||
    name.remainingRefs
  ) {
    throw new Error('Invalid drawing name');
  }
  const handle = name.loadBuffer(name.remainingBits / 8).toString('utf8');
  if (!validName(handle)) throw new Error('Invalid drawing handle');
  return handle;
}

export function createReader(
  config,
  {
    drawingId,
    fetcher = fetch,
    wait = ms => new Promise(resolve => setTimeout(resolve, ms)),
    now = Date.now,
    lookup,
    engine,
    ledger,
    validatorPlan,
    synchronizedTerms,
  } = {},
) {
  const network = tonNetwork(config.network);
  if (typeof drawingId !== 'function') throw Error('Missing geometry verifier');
  const usesRegistry = Boolean(config.controllerCodeHash);
  const itemCodeHash = usesRegistry
    ? config.mintCode?.item && Buffer.from(config.mintCode.item, 'hex').toString('base64')
    : legacyItemCodeHash;
  const { testOnly, origin } = network;
  const vimmersContract = collectionAddress(config.vimmersAddress, network);
  const rpc = publicRpc(network, config.rpc);
  const format = address => address.toString({ testOnly, bounceable: false });
  let nextRequest = 0;

  // Search, archive reads and transaction checks share the public request budget.
  let queue = Promise.resolve();
  function request(url, options, method) {
    const task = queue.then(async () => {
      for (let attempt = 0; ; attempt++) {
        options.signal?.throwIfAborted();
        const delay = nextRequest - now();
        if (delay > 0) await wait(delay);
        options.signal?.throwIfAborted();
        nextRequest = now() + 1100;
        const timeout = AbortSignal.timeout(12000);
        const response = await fetcher(url, {
          credentials: 'omit',
          redirect: 'error',
          ...options,
          signal: options.signal ? AbortSignal.any([options.signal, timeout]) : timeout,
        });
        if (response.status === 429 && attempt < 2) {
          nextRequest = now() + 1500 * (attempt + 1);
          continue;
        }
        if (!response.ok) throw new Error(`TON RPC HTTP ${response.status} (${method})`);
        return response.json();
      }
    });
    queue = task.catch(() => {});
    return task;
  }

  async function get(address, method, stack = [], signal) {
    const { ok, result } = await request(
      rpc,
      {
        signal,
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ address: address.toRawString(), method, stack }),
      },
      method,
    );
    if (!ok || ![0, 1].includes(result?.exit_code) || !Array.isArray(result.stack)) {
      throw new Error(`The contract did not return ${method}`);
    }
    return result.stack;
  }

  function message(address, amount, body) {
    return {
      address: address.toString({ testOnly, bounceable: true }),
      amount: amount.toString(),
      payload: body.toBoc().toString('base64'),
    };
  }
  async function economics() {
    const data = await get(vimmersContract, 'get_config');
    return {
      revision: stackValue(data, 0, 'num'),
      treasury: stackValue(data, 2, 'address'),
      mintFee: stackValue(data, 3, 'num'),
      placementFee: stackValue(data, 4, 'num'),
      saleBps: stackValue(data, 5, 'num'),
      mintPaused: stackValue(data, 6, 'num') === 1n,
      offersPaused: stackValue(data, 7, 'num') === 1n,
    };
  }
  async function state(address) {
    const url = new URL('/api/v2/getAddressInformation', origin);
    url.searchParams.set('address', address.toRawString());
    const { ok, result } = await request(url.href, { method: 'GET' }, 'getAddressInformation');
    if (!ok) throw Error('Contract state unavailable');
    return result;
  }

  async function controllerTerms() {
    // Re-read the current route and template on every payment review.
    const read = async (address, method) =>
      (await get(address, method)).map(([type, value]) => (type === 'num' ? integer(value, type) : boc(value, type)));
    try {
      return await checkRoute(vimmersContract, { state, read, config, expected: config.mintCode });
    } catch (error) {
      throw Object.assign(error, { mintCode: 'CONTROLLER_MISMATCH' });
    }
  }

  async function registryRead(address, method, values) {
    const result = await get(address, method, values.map(numberArg));
    const data = [stackValue(result, 0, 'num'), stackValue(result, 1, 'num')];
    if (method === 'get_registry') data.push(stackValue(result, 2, 'address'));
    return data;
  }
  async function resolveClaim(key, name = false) {
    if (!config.directory) return registryLookup(registryRead, vimmersContract, key, name);
    const map = addresses => ({ get: i => Address.parse(addresses[i]) });
    const { issuers, names } = config.directory;
    return registrationRecord(
      async (a, m, values) => {
        const stack = await get(a, m, values.map(numberArg));
        const optional = (i, kind) =>
          ['null', 'tvm.null'].includes(stack[i]?.[0]) ? null : stackValue(stack, i, kind);
        return [
          optional(0, 'cell'),
          optional(1, 'address'),
          config.directory.storageVersion === 1 ? stackValue(stack, 2, 'num') : undefined,
        ];
      },
      {
        issuers: map(issuers),
        names: map(names),
        storageVersion: config.directory.storageVersion,
        ledger: config.directory.ledger,
      },
      key,
      name,
    );
  }
  const claimStatus = async id =>
    usesRegistry ? resolveClaim(id) : stackValue(await get(vimmersContract, 'claim_status', [numberArg(id)]), 0, 'num');

  const itemAddress = async id =>
    stackValue(await get(vimmersContract, 'get_nft_address_by_index', [numberArg(id)]), 0, 'address');
  const geometry = bytes => Buffer.from(drawingId(bytes)).toString('hex');
  function matchesId(bytes, id) {
    if (!(bytes instanceof Uint8Array) || !bytes.length || bytes.length > canvasBudget.bytes) return false;
    try {
      return geometry(bytes) === id;
    } catch {
      return false;
    } // A damaged cache entry is a miss, never an alternate ID.
  }

  // Derive Item addresses locally from the same initializer as the Collection.
  function derivedItem(id) {
    if (!usesRegistry) return null;
    const code = Cell.fromBase64(config.initializer);
    if (code.hash().toString('hex') !== config.mintCode.initializer) throw Error('Unexpected initializer');
    return {
      id: hexId(id),
      address: format(contractAddress(0, { code, data: identity(vimmersContract, id, config.directory) })),
      derived: true,
    };
  }

  async function readBytes(address, id, individual, signal) {
    const info = await get(address, 'get_drawing_info', [], signal);
    const size = Number(stackValue(info, 2, 'num'));
    if (
      stackValue(info, 0, 'num') !== id ||
      !stackValue(info, 1, 'cell').equals(individual) ||
      size < 1 ||
      size > canvasBudget.bytes
    )
      throw Error('Invalid item drawing descriptor');
    const bytes = new Uint8Array(size);
    for (let offset = 0; offset < size; ) {
      const length = Math.min(16384, size - offset);
      const result = await get(address, 'get_drawing_bytes', [numberArg(offset), numberArg(length)], signal);
      const part = readDrawing(stackValue(result, 0, 'cell'), length);
      if (part.length !== length) throw Error('Incomplete item drawing');
      bytes.set(part, offset);
      offset += length;
    }
    return bytes;
  }

  async function readArt(address, id, signal) {
    const data = await get(address, 'get_nft_data', [], signal);
    if (
      stackValue(data, 0, 'num') !== -1n ||
      stackValue(data, 1, 'num') !== id ||
      !stackValue(data, 2, 'address').equals(vimmersContract)
    ) {
      throw new Error('Item does not match its claim');
    }
    const owner = stackValue(data, 3, 'address');
    const art = stackValue(data, 4, 'cell');
    const bytes = usesRegistry ? await readBytes(address, id, art, signal) : readDrawing(art);
    if (!matchesId(bytes, hexId(id))) throw new Error('Drawing does not match its on-chain ID');
    return { owner, art, bytes };
  }

  // One indexed state read replaces the six getters: the address is derived
  // from the pinned initializer, so an active Item with the pinned code is
  // itself the proof of the mint. Resolves to the decoded Item, to null for an
  // Item that was never installed, or to undefined when the index is
  // unavailable or carries a foreign template and the getters must answer.
  async function indexedDrawing(id) {
    const item = derivedItem(id);
    if (!item) return undefined;
    let state;
    try {
      state = (await accountStates([item])).get(item.address);
    } catch (errorReason) {
      console.warn('[ton] index read failed, using getters', errorReason);
      return undefined;
    }
    if (state?.status !== 'active') return state ? null : undefined;
    const data = decodeArtwork(item, state);
    return data
      ? {
          id: item.id,
          handle: data.handle,
          address: item.address,
          owner: format(data.owner),
          ownerKey: data.owner.toRawString(),
          bytes: data.bytes,
        }
      : itemAt(Address.parse(item.address), id);
  }

  // No name or metadata lookup is needed to render the authenticated bytes.
  async function previewBytes(id) {
    const drawing = await indexedDrawing(id);
    if (drawing !== undefined) return drawing?.bytes ?? null;
    if ((await claimStatus(id)) !== 2n) return null;
    return (await readArt(await itemAddress(id), id)).bytes;
  }

  // A confirmed mint for the gallery and the drawing store: the same read,
  // answered by the getters when the index cannot.
  async function mintedDrawing(id) {
    const drawing = await indexedDrawing(id);
    if (drawing !== undefined) return drawing;
    if ((await claimStatus(id)) !== 2n) return null;
    return readItem(id);
  }

  async function readItem(id) {
    return itemAt(await itemAddress(id), id);
  }
  async function itemAt(address, id) {
    const { owner, art, bytes } = await readArt(address, id);
    const metadata = await get(vimmersContract, 'get_nft_content', [numberArg(id), cellArg(art)]);
    return {
      id: hexId(id),
      handle: readName(stackValue(metadata, 0, 'cell')),
      address: format(address),
      owner: format(owner),
      ownerKey: owner.toRawString(),
      bytes,
    };
  }

  // Keep contract and transport diagnostics out of the mint dialog.
  function mintError(message, mintCode) {
    return Object.assign(new Error(message), { mintCode });
  }

  async function reviewMint(id, handle) {
    if (!validName(handle)) throw mintError(nameRule, 'INVALID_NAME');
    if ((await claimStatus(id)) !== 0n)
      throw mintError('This drawing already has an on-chain claim.', 'DRAWING_CLAIMED');
    if (!usesRegistry) throw mintError('Minting is unavailable for this collection', 'MINT_PAUSED');
    const key = BigInt('0x' + beginCell().storeStringTail(handle.toLowerCase()).endCell().hash().toString('hex'));
    const resolved = await resolveClaim(key, true);
    if (resolved !== noClaim)
      throw mintError('This name is already claimed (names are case-insensitive).', 'NAME_CLAIMED');
    return controllerTerms();
  }

  async function prepareMint(bytes, handle, work, attempt) {
    if (!validName(handle)) throw mintError(nameRule, 'INVALID_NAME');
    const id = BigInt('0x' + geometry(bytes));
    const {
      controller,
      pricing,
      route,
      revision,
      mintFee: price,
      mintPaused,
      codeCells,
      unit,
      receipts,
      template,
      compact,
      strokes,
      geometryMint,
    } = synchronizedTerms ?? (await reviewMint(id, handle));
    if (!geometryMint) throw Error('Validator does not support VMA 1 geometry identity');
    if (mintPaused) throw mintError('Minting is paused on the contract.', 'MINT_PAUSED');
    const token = receipts && attempt ? BigInt('0x' + attempt.replaceAll('-', '')) : undefined;
    const mint = submission(bytes, controller, { id, handle, route, revision, token, template });
    const storage = itemStorage(mint, unit, codeCells);
    const tracking = token
      ? { token: token.toString(16), controller: controller.toRawString(), pricing: pricing.toRawString() }
      : null;
    return {
      id,
      price,
      storage,
      tracking,
      message: message(
        pricing,
        price + validationAllowance(validatorPlan, bytes, work, mint, compact, strokes) + storage,
        mint,
      ),
    };
  }

  const confirmedMint = async id => ((await claimStatus(id)) === 2n ? mintedDrawing(id) : null);

  // One shared wallet read for simultaneous cards. A missing receipt (or an
  // unavailable index) is not evidence that funds have been returned.
  let recent;
  async function history(payer, token) {
    if (recent?.payer !== payer || now() - recent.time >= 3000) recent = { payer, time: now(), pages: new Map() };
    const { pages } = recent;
    const transactions = [];
    // Reconnect scans recent activity. Follow older pages only for a
    // specific saved payment, with a bound on public RPC consumption.
    for (let i = 0; i < (token ? 8 : 1); i++) {
      const cursor = transactions.at(-1);
      if (!pages.has(i)) {
        const url = new URL('/api/v2/getTransactions', origin);
        url.searchParams.set('address', payer);
        url.searchParams.set('limit', '32');
        if (cursor) {
          url.searchParams.set('lt', cursor.previous);
          url.searchParams.set('hash', cursor.previousHash);
          url.searchParams.set('archival', 'true');
        }
        pages.set(
          i,
          request(url.href, { method: 'GET' }, 'getTransactions').then(({ ok, result }) => {
            if (!ok || !Array.isArray(result) || result.length > 32) throw Error('Wallet history unavailable');
            return JSON.parse(engine.wallet_page(payer, JSON.stringify(result)));
          }),
        );
      }
      const page = await pages.get(i);
      if (cursor && (page[0]?.lt !== cursor.previous || page[0]?.hash !== cursor.previousHash))
        throw Error('Incomplete wallet history');
      transactions.push(...page);
      const attempts = walletMints(engine, transactions);
      if (!token || attempts.some(a => a.token === token) || page.length < 32 || page.at(-1).previous === '0')
        return attempts;
    }
    return [];
  }

  async function verifiedRoute({ controller, pricing }) {
    const issuer = Address.parse(controller);
    const code = checkedCode(await state(issuer), 'controller', config);
    const tariff = checkedCode(await state(Address.parse(pricing)), 'pricing', config);
    return (
      supportsReceipts(code, tariff) &&
      stackValue(await get(issuer, 'get_config'), 4, 'address').equals(vimmersContract)
    );
  }

  async function discoverMints(payer) {
    const found = [],
      seen = new Set(),
      verified = new Set();
    for (const attempt of await history(payer)) {
      const { id, controller, pricing, outcome } = attempt;
      if (seen.has(id)) continue;
      const key = controller + ':' + pricing;
      if (!verified.has(key)) {
        if (!(await verifiedRoute(attempt))) continue;
        verified.add(key);
      }
      seen.add(id);
      // The gallery already discovers completed NFTs through ownership.
      if (outcome?.state !== 'minted') found.push(attempt);
    }
    return found;
  }

  async function mintOutcome(id, mint) {
    const encode = value => JSON.stringify(value, (_, v) => (typeof v === 'bigint' ? String(v) : v));
    const io = {
      async invoke(op, raw) {
        switch (op) {
          case 'query':
            return ledger.query(JSON.parse(raw));
          case 'commit':
            return ledger.batch(JSON.parse(raw));
          case 'evidence': {
            const attempt = (await history(mint.payer, mint.token)).find(
              a =>
                a.id === hexId(id) &&
                a.token === mint.token &&
                a.controller === mint.controller &&
                a.pricing === mint.pricing,
            );
            if (!attempt) return 'null';
            if (!(await verifiedRoute(attempt))) throw Error('Wrong mint route');
            return encode({ handle: attempt.handle, outcome: attempt.outcome });
          }
          case 'claim':
            return String(await claimStatus(id));
          case 'item':
            return encode(await (lookup ?? mintedDrawing)(id));
          case 'name': {
            const key = BigInt(
              '0x' + beginCell().storeStringTail(JSON.parse(raw).toLowerCase()).endCell().hash().toString('hex'),
            );
            const name = await resolveClaim(key, true);
            return name === noClaim ? '-1' : hexId(name);
          }
          default:
            throw Error('Unknown settlement read');
        }
      },
    };
    try {
      return JSON.parse(await engine.mint_outcome(io, encode({ ...mint, id: hexId(id) }), !!ledger));
    } catch (error) {
      throw Error(String(error));
    }
  }

  async function page(offset = 0, ownerKey) {
    const url = new URL('/api/v3/nft/items', origin);
    const limit = 100;
    url.searchParams.set('collection_address', vimmersContract.toRawString());
    if (ownerKey) url.searchParams.set('owner_address', ownerKey);
    url.searchParams.set('limit', limit);
    url.searchParams.set('offset', offset);
    const { nft_items: rows } = await request(url.href, { method: 'GET' }, 'nft/items');
    if (!Array.isArray(rows)) throw new Error('Invalid TON index response');
    const items = [];
    for (const row of rows) {
      if (!row.init || !row.owner_address || !validName(row.content?.name)) continue;
      const owner = Address.parse(row.owner_address);
      // Drawing IDs are unsigned 256-bit hashes, never JavaScript numbers.
      if (
        !Address.parse(row.collection_address).equals(vimmersContract) ||
        typeof row.index !== 'string' ||
        !/^\d{1,78}$/.test(row.index) ||
        BigInt(row.index) > maxId ||
        (ownerKey && owner.toRawString() !== ownerKey)
      )
        throw new Error('Invalid Vimmers index entry');
      items.push({
        id: hexId(BigInt(row.index)),
        handle: row.content.name,
        address: format(Address.parse(row.address)),
        owner: format(owner),
        ownerKey: owner.toRawString(),
        codeHash: row.code_hash,
        dataHash: row.data_hash,
      });
    }
    return { items, offset: offset + rows.length, done: rows.length < limit };
  }

  // Discovery is a hint, not an authority for names, ownership or content.
  // Derive the addresses locally from the same initializer as the Collection.
  async function search(prefix, after, cache, signal) {
    const params = new URLSearchParams({ q: prefix });
    const limit = after ? 100 : 50;
    if (after) {
      params.set('after', after);
      params.set('limit', String(limit));
    }
    const response = await fetcher('/api/search?' + params, {
      credentials: 'omit',
      redirect: 'error',
      signal: AbortSignal.any([signal, AbortSignal.timeout(12000)]),
    });
    if (!response.ok) throw Error('Search HTTP ' + response.status);
    const { rows, more } = await response.json();
    if (!Array.isArray(rows) || rows.length > limit || typeof more !== 'boolean' || (more && rows.length !== limit)) {
      throw Error('Invalid search page');
    }
    let cursor = after || '';
    const items = rows.map(({ name, id }) => {
      if (
        !validName(name) ||
        name !== name.toLowerCase() ||
        !name.startsWith(prefix) ||
        name <= cursor ||
        typeof id !== 'string' ||
        !/^[0-9a-f]{64}$/.test(id)
      )
        throw Error('Invalid search result');
      cursor = name;
      return { ...derivedItem(BigInt('0x' + id)), searchName: name };
    });
    return { items: await drawings(items, cache, signal, limit), after: more ? cursor : null };
  }

  // Only for the reviewed Drawing and Artwork layouts in mint/drawing.tolk.
  function decodeDrawingItem(item, data) {
    if (!data.loadAddress().equals(vimmersContract) || hexId(data.loadUintBig(256)) !== item.id) return;
    data.skip(64); // issuance
    const owner = data.loadAddress();
    if (item.ownerKey && owner.toRawString() !== item.ownerKey) return;
    const art = data.loadRef().beginParse(),
      tree = data.loadRef();
    data.endParse();
    const name = art.loadRef().beginParse();
    if (name.remainingRefs || name.remainingBits > 512) return;
    const handle = name.loadStringTail();
    if (!validName(handle) || (item.handle && item.handle !== handle)) return;
    const size = art.loadUint(32);
    if (!size || size > canvasBudget.bytes || !art.loadBuffer(32).equals(tree.hash())) return;
    art.endParse();
    const bytes = readContentTree(tree);
    if (bytes.length === size && matchesId(bytes, item.id)) return { owner, handle, bytes: Uint8Array.from(bytes) };
  }

  function decodeArtwork(item, state) {
    if (
      !itemCodeHash ||
      state?.status !== 'active' ||
      state.code_hash !== itemCodeHash ||
      (!item.derived && (item.codeHash !== itemCodeHash || state.data_hash !== item.dataHash)) ||
      state.code_boc.length > 36_000 ||
      state.data_boc.length > 500_000
    )
      return;
    const root = Cell.fromBase64(state.data_boc);
    if (
      root.isExotic ||
      root.hash().toString('base64') !== state.data_hash ||
      Cell.fromBase64(state.code_boc).hash().toString('base64') !== itemCodeHash
    )
      return;
    const data = root.beginParse();
    if (usesRegistry) return decodeDrawingItem(item, data);
    if (
      hexId(data.loadUintBig(256)) !== item.id ||
      !data.loadAddress().equals(vimmersContract) ||
      data.loadAddress().toRawString() !== item.ownerKey ||
      !data.loadBit()
    )
      return;
    data.skip(64); // epoch
    data.loadCoins(); // escrow
    if (data.loadRef().beginParse().loadStringTail() !== item.handle) return;
    const bytes = readDrawing(data.loadRef());
    data.loadMaybeRef(); // offers
    data.loadMaybeRef(); // lastSale
    data.endParse();
    if (matchesId(bytes, item.id)) return { bytes };
  }

  async function accountStates(items, signal) {
    const url = new URL('/api/v3/accountStates', origin);
    url.searchParams.set('include_boc', 'true');
    for (const item of items) url.searchParams.append('address', item.address);
    const { accounts } = await request(url.href, { method: 'GET', signal }, 'accountStates');
    const states = new Map();
    for (const state of accounts) {
      try {
        states.set(format(Address.parse(state.address)), state);
      } catch {
        /* An unusable address must not discard the rest of the batch. */
      }
    }
    return states;
  }

  async function drawings(items, cache, signal, batchSize = 50) {
    const rows = await Promise.all(
      items.map(async item => {
        const key = [config.network, format(vimmersContract), item.address, item.id];
        // A search hint has no authenticated name or owner, even on an art cache hit.
        const bytes = item.searchName ? undefined : await cache.get(key).catch(() => undefined);
        return { item, key, bytes: matchesId(bytes, item.id) ? bytes : undefined };
      }),
    );
    const missing = rows.filter(row => !row.bytes);
    // Bound URL length and response size; cache hits never consume batch slots.
    for (let i = 0; i < missing.length; i += batchSize) {
      const batch = missing.slice(i, i + batchSize);
      const known = batch.filter(({ item }) => item.searchName || (itemCodeHash && item.codeHash === itemCodeHash));
      let states;
      if (known.length) {
        try {
          states = await accountStates(
            known.map(row => row.item),
            signal,
          );
        } catch {
          /* The V2 getter can still be available when the index is down. */
        }
      }
      for (const row of batch) {
        const { item, key } = row;
        signal?.throwIfAborted();
        let data;
        try {
          data = decodeArtwork(item, states?.get(item.address));
        } catch {
          /* Fall back only for this malformed or incompatible item. */
        }
        data ??= await readArt(Address.parse(item.address), BigInt('0x' + item.id), signal);
        if (data.owner) row.item = { ...item, owner: format(data.owner), ownerKey: data.owner.toRawString() };
        if (item.searchName) {
          const handle = data.handle ?? data.art.beginParse().loadStringTail();
          if (!validName(handle) || handle.toLowerCase() !== item.searchName)
            throw Error('Search name does not match Item');
          row.item.handle = handle;
        }
        row.bytes = data.bytes;
        await cache.put(key, row.bytes).catch(() => {});
      }
    }
    return rows.map(({ item, bytes }) => ({ ...item, bytes }));
  }

  // Historical NFT contracts only. The current registry gallery has no offers or
  // sale history. The legacy lastSale getter field is a single key, not a log.
  async function market(item) {
    // An indexed address is a discovery hint, not authority for an offer.
    const canonical = await itemAddress(BigInt('0x' + item.id));
    if (!canonical.equals(Address.parse(item.address))) throw new Error('Item does not match its claim');
    const data = await get(Address.parse(item.address), 'get_market');
    const owner = stackValue(data, 0, 'address');
    return {
      ownerKey: owner.toRawString(),
      owner: format(owner),
      epoch: stackValue(data, 1, 'num'),
      lastSale: stackValue(data, 3, 'num'),
    };
  }
  async function prepareOffer(item, buyerKey, price) {
    if (price <= 0n || price >= 1n << 120n) throw Error('Enter a positive TON amount.');
    const { ownerKey, epoch } = await market(item);
    if (buyerKey === ownerKey) throw Error('You cannot make an offer on your own item.');
    const { revision, treasury, placementFee, saleBps, offersPaused } = await economics();
    if (offersPaused) throw Error('New offers are paused on the contract.');
    const nonce = new DataView(globalThis.crypto.getRandomValues(new Uint8Array(8)).buffer).getBigUint64(0);
    const id = BigInt('0x' + item.id);
    const key = offerKey(Address.parse(buyerKey), { nonce, epoch, price, saleBps, treasury });
    const body = placeOfferBody({ id, nonce, epoch, revision, price });
    return {
      key,
      price,
      placementFee,
      saleFee: (price * saleBps) / 10_000n,
      storage: offerStorage,
      allowance: offerAllowance,
      message: message(vimmersContract, price + placementFee + offerAllowance, body),
    };
  }
  function parseOffer(key, cell) {
    const s = cell.beginParse();
    const buyer = s.loadAddress();
    const treasury = s.loadAddress();
    const price = s.loadCoins(),
      saleBps = s.loadUintBig(16),
      epoch = s.loadUintBig(64);
    s.endParse();
    return {
      key,
      buyer: format(buyer),
      buyerKey: buyer.toRawString(),
      treasury: format(treasury),
      price,
      saleFee: (price * saleBps) / 10_000n,
      epoch,
    };
  }
  async function offerPage(item, after = noClaim) {
    const address = Address.parse(item.address),
      offers = [];
    let cursor = after;
    for (let i = 0; i < 3; i++) {
      const row = await get(address, 'next_offer', [numberArg(cursor)]);
      const key = stackValue(row, 0, 'num');
      if (key === noClaim) return { offers, cursor, done: true };
      if (key <= cursor || key > maxId) throw Error('Invalid offer cursor');
      offers.push(parseOffer(key, stackValue(row, 1, 'cell')));
      cursor = key;
    }
    return { offers, cursor, done: false };
  }
  async function getOffer(item, key) {
    const data = await get(Address.parse(item.address), 'get_offer', [numberArg(key)]);
    return stackValue(data, 0, 'num') === 1n ? parseOffer(key, stackValue(data, 1, 'cell')) : null;
  }
  function prepareOfferAction(item, key, accept) {
    return message(Address.parse(item.address), actionAllowance, accept ? acceptOfferBody(key) : cancelOfferBody(key));
  }
  const gallery = {
    matchesId,
    page,
    drawings,
    prepareMint,
    confirmedMint,
    previewBytes,
    mintedDrawing,
    address: format(vimmersContract),
    network: config.network,
  };
  if (usesRegistry) return { ...gallery, search, discoverMints, mintOutcome, reviewMint };
  // Retain the frozen market contract API for historical collections.
  return { ...gallery, market, prepareOffer, offerPage, getOffer, prepareOfferAction };
}
