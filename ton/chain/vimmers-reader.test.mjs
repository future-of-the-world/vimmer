import test from 'node:test';
import assert from 'node:assert/strict';
import { Address, beginCell, Cell, contractAddress } from '@ton/core';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { code } from '../cli/testnet.mjs';
import { artwork, identity } from '../protocol/drawing-item.mjs';
import { createReader as readerWith, readDrawing } from './vimmers-reader.mjs';

const config = { vimmersAddress: `0:${'f'.repeat(64)}`, network: 'testnet', rpc: 'https://rpc.invalid' };
const result = num => Response.json({ ok: true, result: { exit_code: 0, stack: [['num', num.toString()]] } });

const owner = '0:' + '1'.repeat(64);
const drawingId = canvasEngine().drawing_id;
const createReader = (config, options) => readerWith(config, { drawingId, ...options });
const idOf = bytes => Buffer.from(drawingId(bytes)).toString('hex');
const dots = n => Buffer.concat([Buffer.from('564d4101e0', 'hex'), Buffer.alloc(n)]);
const art = new Uint8Array(dots(0));
const hash = idOf(art);
const row = {
  init: true,
  index: BigInt('0x' + hash).toString(),
  collection_address: config.vimmersAddress,
  owner_address: owner,
  address: '0:' + '2'.repeat(64),
  content: { name: 'Compass' },
};

test('My restricts V3 discovery by wallet; Find reads full-width IDs without artwork', async () => {
  const requests = [];
  const reader = createReader(config, {
    wait: async () => {},
    fetcher: async (url, options) => {
      assert.equal(options.method, 'GET');
      const request = new URL(url);
      assert.equal(request.origin + request.pathname, 'https://testnet.toncenter.com/api/v3/nft/items');
      requests.push(request.searchParams);
      return Response.json({ nft_items: requests.length === 1 ? [row, ...Array(99).fill({ init: false })] : [row] });
    },
  });
  const first = await reader.page(0, owner);
  assert.equal(first.items.length, 1);
  assert.equal(first.items[0].id, hash);
  assert.equal(first.items[0].handle, 'Compass');
  assert.equal(first.done, false);
  assert.equal((await reader.page(first.offset, owner)).done, true);
  await reader.page();
  assert.equal(requests[0].get('collection_address'), config.vimmersAddress);
  assert.equal(requests[0].get('owner_address'), owner);
  assert.equal(requests[1].get('offset'), '100');
  assert.equal(requests[2].has('owner_address'), false);
});

test('rejects unrelated collections and lossy numeric IDs', async () => {
  for (const bad of [{ collection_address: owner }, { index: 123 }, { index: (1n << 256n).toString() }]) {
    const reader = createReader(config, { fetcher: async () => Response.json({ nft_items: [{ ...row, ...bad }] }) });
    await assert.rejects(reader.page(), /Invalid Vimmers index entry/);
  }
});

test('batch uncached state reads by address, verify ItemData, and fall back only for incompatible rows', async () => {
  const template = await code('item');
  const codeHash = template.hash().toString('base64');
  const states = new Map();
  const rows = Array.from({ length: 53 }, (_, i) => {
    const address = '0:' + (i + 10).toString(16).padStart(64, '0');
    const content = dots(i);
    const id = BigInt('0x' + idOf(content));
    const data = beginCell()
      .storeUint(id, 256)
      .storeAddress(Address.parse(config.vimmersAddress))
      .storeAddress(Address.parse(owner))
      .storeBit(true)
      .storeUint(0, 64)
      .storeCoins(0)
      .storeRef(beginCell().storeStringTail('Compass'))
      .storeRef(beginCell().storeBuffer(content))
      .storeBit(false)
      .storeBit(false)
      .endCell();
    const dataHash = data.hash().toString('base64');
    states.set(address, {
      address,
      status: 'active',
      code_hash: codeHash,
      data_hash: dataHash,
      code_boc: template.toBoc().toString('base64'),
      data_boc: data.toBoc().toString('base64'),
    });
    return { ...row, address, index: id.toString(), code_hash: codeHash, data_hash: dataHash };
  });
  const batches = [],
    methods = [];
  const reader = createReader(config, {
    wait: async () => {},
    fetcher: async (url, { body }) => {
      if (body) {
        methods.push(JSON.parse(body).method);
        return result(1); // invalid item data must not populate the cache
      }
      const request = new URL(url);
      if (request.pathname.endsWith('/nft/items')) return Response.json({ nft_items: rows });
      assert.equal(request.pathname, '/api/v3/accountStates');
      const addresses = request.searchParams.getAll('address').map(a => Address.parse(a).toRawString());
      batches.push(addresses.length);
      return Response.json({ accounts: addresses.reverse().map(address => states.get(address)) });
    },
  });
  const { items } = await reader.page();
  const saved = new Map([[items[0].id, art]]);
  const cache = { get: async key => saved.get(key.at(-1)), put: async (key, data) => saved.set(key.at(-1), data) };
  const loaded = await reader.drawings(items, cache);
  assert.deepEqual(
    loaded.map(item => item.bytes.length - 5),
    items.map((_, i) => i),
  );
  await reader.drawings(items, cache);
  assert.deepEqual(batches, [50, 2]);
  assert.deepEqual(methods, []);
  saved.clear();
  states.get(rows[1].address).data_boc = states.get(rows[0].address).data_boc;
  await assert.rejects(reader.drawings(items.slice(0, 2), cache), /Item does not match/);
  assert.deepEqual(methods, ['get_nft_data']);
  assert(saved.has(items[0].id) && !saved.has(items[1].id));
});

test('Find loads 50 drawings first and 100 per continuation, one account batch each', async () => {
  const template = await code('mint/item'),
    initializer = await code('mint/initializer');
  const registryConfig = {
    ...config,
    controllerCodeHash: 'registryConfig',
    initializer: initializer.toBoc().toString('base64'),
    mintCode: { item: template.hash().toString('hex'), initializer: initializer.hash().toString('hex') },
  };
  const calls = [],
    collection = Address.parse(config.vimmersAddress);
  const rows = Array.from({ length: 151 }, (_, i) => {
    const bytes = dots(i);
    const id = idOf(bytes);
    const name = 'cat' + String(i).padStart(3, '0');
    const { descriptor, content } = artwork(bytes, name);
    const data = beginCell()
      .storeAddress(collection)
      .storeBuffer(Buffer.from(id, 'hex'))
      .storeUint(i + 1, 64)
      .storeAddress(Address.parse(owner))
      .storeRef(descriptor)
      .storeRef(content)
      .endCell();
    return { name, id, data };
  });
  let page;
  const reader = createReader(registryConfig, {
    wait: async () => {},
    fetcher: async url => {
      const request = new URL(url, 'https://vimmer.dev');
      if (request.pathname === '/api/search') {
        calls.push(request.search);
        const after = request.searchParams.get('after');
        const start = after ? rows.findIndex(r => r.name === after) + 1 : 0;
        page = rows.slice(start, start + Number(request.searchParams.get('limit') ?? 50));
        return Response.json({
          rows: page.map(({ name, id }) => ({ name, id })),
          more: start + page.length < rows.length,
        });
      }
      const addresses = request.searchParams.getAll('address');
      calls.push(addresses.length);
      return Response.json({
        accounts: addresses.map((address, i) => ({
          address,
          status: 'active',
          code_hash: template.hash().toString('base64'),
          code_boc: template.toBoc().toString('base64'),
          data_hash: page[i].data.hash().toString('base64'),
          data_boc: page[i].data.toBoc().toString('base64'),
        })),
      });
    },
  });
  const find = after => reader.search('cat', after, { put: async () => {} }, new AbortController().signal);
  const first = await find(null),
    next = await find(first.after),
    last = await find(next.after);
  assert.equal(last.after, null);
  assert.deepEqual(
    [...first.items, ...next.items, ...last.items].map(i => i.handle),
    rows.map(r => r.name),
  );
  assert.deepEqual(calls, ['?q=cat', 50, '?q=cat&after=cat049&limit=100', 100, '?q=cat&after=cat149&limit=100', 1]);
});

test('registry batches verify code, descriptor, tree and drawing identity before caching', async () => {
  const template = await code('mint/item');
  const codeHash = template.hash().toString('base64');
  const registryConfig = {
    ...config,
    controllerCodeHash: 'registryConfig',
    mintCode: { item: template.hash().toString('hex') },
  };
  const states = new Map(),
    saved = new Map(),
    batches = [],
    methods = [];
  const rows = Array.from({ length: 100 }, (_, i) => {
    const bytes = dots(i);
    const id = idOf(bytes);
    const address = '0:' + (i + 10).toString(16).padStart(64, '0');
    const { descriptor, content } = artwork(bytes, 'Compass');
    const data = beginCell()
      .storeAddress(Address.parse(config.vimmersAddress))
      .storeBuffer(Buffer.from(id, 'hex'))
      .storeUint(i + 1, 64)
      .storeAddress(Address.parse(owner))
      .storeRef(descriptor)
      .storeRef(content)
      .endCell();
    const dataHash = data.hash().toString('base64');
    states.set(address, {
      address,
      status: 'active',
      code_hash: codeHash,
      data_hash: dataHash,
      code_boc: template.toBoc().toString('base64'),
      data_boc: data.toBoc().toString('base64'),
    });
    return { ...row, address, index: BigInt('0x' + id).toString(), code_hash: codeHash, data_hash: dataHash };
  });
  const reader = createReader(registryConfig, {
    wait: async () => {},
    fetcher: async (url, { body }) => {
      if (body) {
        methods.push(JSON.parse(body).method);
        return result(1);
      }
      const request = new URL(url);
      if (request.pathname.endsWith('/nft/items')) return Response.json({ nft_items: rows });
      assert.equal(request.searchParams.get('include_boc'), 'true');
      const addresses = request.searchParams.getAll('address').map(a => Address.parse(a).toRawString());
      batches.push(addresses.length);
      return Response.json({ accounts: [{}, ...addresses.reverse().map(a => states.get(a))] });
    },
  });
  const { items } = await reader.page();
  const cache = { get: async key => saved.get(key.at(-1)), put: async (key, data) => saved.set(key.at(-1), data) };
  const loaded = await reader.drawings(items, cache);
  assert.deepEqual(
    loaded.map(item => item.bytes.slice().buffer.byteLength),
    items.map((_, i) => i + 5),
  );
  await reader.drawings(items, cache);
  assert.deepEqual(batches, [50, 50]);
  assert.deepEqual(methods, []);
  saved.clear();
  const address = rows[0].address,
    state = states.get(address);
  for (const change of [{ code_boc: state.data_boc }, { data_hash: 'stale' }, { data_boc: 'invalid' }, null]) {
    states.set(address, change && { ...state, ...change });
    await assert.rejects(reader.drawings(items.slice(0, 1), cache), /Item does not match/);
  }
  // Even when the index and account hashes agree, the descriptor must bind
  // the actual tree and the reconstructed bytes must match the drawing ID.
  const data = Cell.fromBase64(state.data_boc);
  const other = Cell.fromBase64(states.get(rows[1].address).data_boc);
  for (const refs of [[data.refs[0], other.refs[1]], other.refs]) {
    const changed = new Cell({ bits: data.bits, refs });
    const dataHash = changed.hash().toString('base64');
    states.set(address, { ...state, data_hash: dataHash, data_boc: changed.toBoc().toString('base64') });
    await assert.rejects(reader.drawings([{ ...items[0], dataHash }], cache), /Item does not match/);
  }
  states.set(address, state);
  const calls = batches.length;
  await assert.rejects(reader.drawings([{ ...items[0], codeHash: 'unknown' }], cache), /Item does not match/);
  assert.equal(batches.length, calls);
  assert.deepEqual(methods, Array(7).fill('get_nft_data'));
  assert.equal(saved.size, 0);
});

test('only hash-verified artwork is cached; cache failures never block chain reads', async () => {
  let reads = 0,
    stored,
    bytes = art;
  const cell = c => ['cell', { bytes: c.endCell().toBoc().toString('base64') }];
  const address = a => cell(beginCell().storeAddress(Address.parse(a)));
  const reader = createReader(config, {
    wait: async () => {},
    fetcher: async (_url, { body }) => {
      if (!body) return Response.json({ nft_items: [row] });
      assert.equal(JSON.parse(body).method, 'get_nft_data');
      reads++;
      return Response.json({
        ok: true,
        result: {
          exit_code: 0,
          stack: [
            ['num', '-1'],
            ['num', row.index],
            address(config.vimmersAddress),
            address(owner),
            cell(beginCell().storeBuffer(Buffer.from(bytes))),
          ],
        },
      });
    },
  });
  const [item] = (await reader.page()).items;
  const cache = {
    get: async () => stored,
    put: async (_key, data) => {
      stored = data;
    },
  };
  const drawing = async (row, store) => (await reader.drawings([row], store))[0];
  assert.deepEqual((await drawing(item, cache)).bytes, art);
  assert.deepEqual(stored, art);
  const changed = { ...item, ownerKey: 'changed' };
  assert.equal((await drawing(changed, cache)).ownerKey, 'changed');
  assert.equal(reads, 1);
  stored = Uint8Array.of(9);
  await drawing(item, cache);
  assert.equal(reads, 2);
  const disabled = async () => {
    throw Error('storage disabled');
  };
  await drawing(item, { get: disabled, put: disabled });
  assert.equal(reads, 3);
  bytes = Uint8Array.of(4);
  stored = undefined;
  await assert.rejects(drawing(item, cache), /does not match/);
  assert.equal(stored, undefined);
});

test('previews require a confirmed claim and hash-verified item bytes', async () => {
  let status = 1,
    bytes = art;
  const cell = builder => ['cell', { bytes: builder.endCell().toBoc().toString('base64') }];
  const address = value => cell(beginCell().storeAddress(Address.parse(value)));
  const reader = createReader(config, {
    wait: async () => {},
    fetcher: async (_, { body }) => {
      const { method, stack } = JSON.parse(body);
      if (method === 'claim_status') return result(status);
      if (method === 'get_nft_address_by_index') {
        assert.deepEqual(stack, [['num', row.index]]);
        return Response.json({ ok: true, result: { exit_code: 0, stack: [address(row.address)] } });
      }
      assert.equal(method, 'get_nft_data');
      return Response.json({
        ok: true,
        result: {
          exit_code: 0,
          stack: [
            ['num', '-1'],
            ['num', row.index],
            address(config.vimmersAddress),
            address(owner),
            cell(beginCell().storeBuffer(Buffer.from(bytes))),
          ],
        },
      });
    },
  });
  const read = () => reader.previewBytes(BigInt(row.index));
  assert.equal(await read(), null);
  status = 2;
  assert.deepEqual(await read(), art);
  bytes = Uint8Array.of(9);
  await assert.rejects(read(), /on-chain ID/);
});

test('registry preview renders from one indexed state and only falls back to the getters when needed', async () => {
  const template = await code('mint/item'),
    initializer = await code('mint/initializer');
  const registryConfig = {
    ...config,
    controllerCodeHash: 'registryConfig',
    initializer: initializer.toBoc().toString('base64'),
    mintCode: { item: template.hash().toString('hex'), initializer: initializer.hash().toString('hex') },
  };
  const bytes = Buffer.concat([Buffer.from('564d4101e0', 'hex'), Buffer.alloc(7)]);
  const id = BigInt('0x' + idOf(bytes));
  const { descriptor, content } = artwork(bytes, 'symbol');
  const data = beginCell()
    .storeAddress(Address.parse(config.vimmersAddress))
    .storeBuffer(Buffer.from(id.toString(16).padStart(64, '0'), 'hex'))
    .storeUint(1, 64)
    .storeAddress(Address.parse(owner))
    .storeRef(descriptor)
    .storeRef(content)
    .endCell();
  const address = contractAddress(0, {
    code: initializer,
    data: identity(Address.parse(config.vimmersAddress), id),
  }).toString({ testOnly: true, bounceable: false });
  const state = {
    address,
    status: 'active',
    code_hash: template.hash().toString('base64'),
    data_hash: data.hash().toString('base64'),
    code_boc: template.toBoc().toString('base64'),
    data_boc: data.toBoc().toString('base64'),
  };
  let current = state,
    available = true;
  const calls = [];
  const cell = builder => ['cell', { bytes: builder.endCell().toBoc().toString('base64') }];
  const account = value => cell(beginCell().storeAddress(Address.parse(value)));
  const reader = createReader(registryConfig, {
    wait: async () => {},
    fetcher: async (url, { body }) => {
      if (!body) {
        calls.push('accountStates');
        if (!available) throw Error('index down');
        const request = new URL(url);
        assert.equal(request.pathname, '/api/v3/accountStates');
        assert.deepEqual(request.searchParams.getAll('address'), [address]);
        assert.equal(request.searchParams.get('include_boc'), 'true');
        return Response.json({ accounts: [current] });
      }
      const { method } = JSON.parse(body);
      calls.push(method);
      if (method === 'get_registry') {
        return Response.json({
          ok: true,
          result: { exit_code: 0, stack: [['num', '-1'], ['num', '0'], account(owner)] },
        });
      }
      assert.equal(method, 'get_nft_data');
      return Response.json({
        ok: true,
        result: {
          exit_code: 0,
          stack: [['num', '-1'], ['num', id.toString()], account(owner), account(owner), cell(beginCell())],
        },
      });
    },
  });
  // The happy path is one indexed read; no getter runs.
  assert.deepEqual(await reader.previewBytes(id), new Uint8Array(bytes));
  assert.deepEqual(calls, ['accountStates']);
  // An Item that was never installed is not a minted drawing; still one read.
  calls.length = 0;
  current = { ...state, status: 'uninitialized' };
  assert.equal(await reader.previewBytes(id), null);
  assert.deepEqual(calls, ['accountStates']);
  // A foreign template may keep the getter ABI: only the Item getters run, no registry lookup.
  calls.length = 0;
  current = { ...state, code_hash: 'other' };
  await assert.rejects(reader.previewBytes(id), /Item does not match/);
  assert.deepEqual(calls, ['accountStates', 'get_nft_data']);
  // An unavailable index falls back to the registry claim status.
  calls.length = 0;
  current = state;
  available = false;
  assert.equal(await reader.previewBytes(id), null);
  assert.deepEqual(calls, ['accountStates', 'get_registry']);
});

test('mint preflight rejects pending and completed claims before quoting a retry', async () => {
  for (const status of [1, 2]) {
    const reader = createReader(config, {
      fetcher: async (_url, { body }) => {
        assert.equal(JSON.parse(body).method, 'claim_status');
        return result(status);
      },
    });
    await assert.rejects(reader.prepareMint(Uint8Array.of(1), 'bad name'), { mintCode: 'INVALID_NAME' });
    await assert.rejects(reader.prepareMint(art, 'compass_needle'), {
      message: /already has an on-chain claim/,
      mintCode: 'DRAWING_CLAIMED',
    });
  }
});

test('rate limits retry the same index page with backoff', async () => {
  let calls = 0;
  const delays = [];
  const reader = createReader(config, {
    now: () => 0,
    wait: async delay => delays.push(delay),
    fetcher: async () => {
      if (++calls < 3) return new Response(null, { status: 429 });
      return Response.json({ nft_items: [] });
    },
  });
  assert.equal((await reader.page(100)).done, true);
  assert.equal(calls, 3);
  assert.deepEqual(delays, [1500, 3000]);
});

test('the registry gallery does not expose historical market or offer methods', () => {
  const reader = createReader({ ...config, controllerCodeHash: 'registryConfig' });
  for (const method of ['market', 'prepareOffer', 'offerPage', 'getOffer', 'prepareOfferAction']) {
    assert.equal(method in reader, false, method);
  }
});

test('historical NFT recovery and offer reads go straight to the contract without protocol requests', async () => {
  const methods = [];
  const reader = createReader(config, {
    wait: async () => {},
    fetcher: async (_url, { body }) => {
      const { method } = JSON.parse(body);
      methods.push(method);
      if (methods.length === 1) throw Error('offline');
      return result(0);
    },
  });
  await assert.rejects(reader.market({ id: hash }), /offline/);
  await reader.confirmedMint(1n);
  assert.deepEqual(methods, ['get_nft_address_by_index', 'claim_status']);
  assert.throws(() => createReader({ ...config, network: 'unknown' }), /Unsupported TON network/);
});

test('mainnet uses the matching RPC, index and friendly address flags', async () => {
  const reader = createReader(
    { ...config, network: 'mainnet', rpc: undefined },
    {
      wait: async () => {},
      fetcher: async (url, { method }) => {
        if (method === 'GET') {
          assert.equal(new URL(url).origin, 'https://toncenter.com');
          return Response.json({ nft_items: [row] });
        }
        assert.equal(url, 'https://toncenter.com/api/v2/runGetMethod');
        return result(0);
      },
    },
  );
  const { items } = await reader.page(0);
  assert.equal(Address.parseFriendly(items[0].address).isTestOnly, false);
  await reader.confirmedMint(1n);
  assert.throws(
    () => createReader({ ...config, network: 'mainnet', rpc: 'https://testnet.toncenter.com/api/v2/runGetMethod' }),
    /does not match/,
  );
  assert.throws(
    () =>
      createReader({
        ...config,
        network: 'mainnet',
        vimmersAddress: Address.parse(config.vimmersAddress).toString({ testOnly: true }),
      }),
    /does not match/,
  );
});

test('drawing chains preserve byte order and reject branching or unaligned cells', () => {
  const bytes = Uint8Array.from({ length: 8192 }, (_, i) => i & 255);
  let chain;
  for (let offset = Math.floor((bytes.length - 1) / 127) * 127; offset >= 0; offset -= 127) {
    const cell = beginCell().storeBuffer(Buffer.from(bytes.subarray(offset, offset + 127)));
    if (chain) cell.storeRef(chain);
    chain = cell.endCell();
  }
  assert.deepEqual(readDrawing(chain), bytes);
  const byte = beginCell().storeUint(1, 8).endCell();
  assert.throws(
    () => readDrawing(beginCell().storeUint(2, 8).storeRef(byte).storeRef(byte).endCell()),
    /Invalid drawing cell/,
  );
  assert.throws(() => readDrawing(beginCell().storeBit(1).endCell()), /Invalid drawing cell/);
});
