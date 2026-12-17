import test from 'node:test';
import assert from 'node:assert/strict';
import { Address, beginCell } from '@ton/core';
import { createHash } from 'node:crypto';
import { code } from './testnet.mjs';
import { createReader, readDrawing } from './vimmers-reader.mjs';

const config = { vimmersAddress: `0:${'f'.repeat(64)}`, network: 'testnet', rpc: 'https://rpc.invalid' };
const result = num => Response.json({ ok: true, result: { exit_code: 0, stack: [['num', num.toString()]] } });

const owner = '0:' + '1'.repeat(64);
const art = Uint8Array.of(1, 2, 3);
const hash = createHash('sha256').update(art).digest('hex');
const row = { init: true, index: BigInt('0x' + hash).toString(), collection_address: config.vimmersAddress,
  owner_address: owner, address: '0:' + '2'.repeat(64), content: {name: 'Compass'} };

test('My restricts V3 discovery by wallet; Find reads full-width IDs without artwork', async () => {
  const requests = [];
  const reader = createReader(config, {wait: async () => {}, fetcher: async (url, options) => {
    assert.equal(options.method, 'GET');
    const request = new URL(url);
    assert.equal(request.origin + request.pathname, 'https://testnet.toncenter.com/api/v3/nft/items');
    requests.push(request.searchParams);
    return Response.json({nft_items: requests.length === 1 ? [row, ...Array(99).fill({init:false})] : [row]});
  }});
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
  for (const bad of [{collection_address:owner}, {index:123}, {index:(1n << 256n).toString()}]) {
    const reader = createReader(config, {fetcher:async () => Response.json({nft_items:[{...row,...bad}]})});
    await assert.rejects(reader.page(), /Invalid Vimmers index entry/);
  }
});

test('batch uncached state reads by address, verify ItemData, and fall back only for incompatible rows', async () => {
  const template = await code('item');
  const codeHash = template.hash().toString('base64');
  const states = new Map();
  const rows = Array.from({length: 53}, (_, i) => {
    const address = '0:' + (i+10).toString(16).padStart(64, '0');
    const content = Buffer.from([i]);
    const id = BigInt('0x' + createHash('sha256').update(content).digest('hex'));
    const data = beginCell().storeUint(id, 256).storeAddress(Address.parse(config.vimmersAddress))
      .storeAddress(Address.parse(owner)).storeBit(true).storeUint(0, 64).storeCoins(0)
      .storeRef(beginCell().storeStringTail('Compass')).storeRef(beginCell().storeBuffer(content))
      .storeBit(false).storeBit(false).endCell();
    const dataHash = data.hash().toString('base64');
    states.set(address, {address, status:'active', code_hash:codeHash, data_hash:dataHash,
      code_boc:template.toBoc().toString('base64'), data_boc:data.toBoc().toString('base64')});
    return {...row, address, index:id.toString(), code_hash:codeHash, data_hash:dataHash};
  });
  const batches = [], methods = [];
  const reader = createReader(config, {wait:async () => {}, fetcher:async (url,{body}) => {
    if (body) {
      methods.push(JSON.parse(body).method);
      return result(1); // invalid item data must not populate the cache
    }
    const request = new URL(url);
    if (request.pathname.endsWith('/nft/items')) return Response.json({nft_items:rows});
    assert.equal(request.pathname, '/api/v3/accountStates');
    const addresses = request.searchParams.getAll('address').map(a => Address.parse(a).toRawString());
    batches.push(addresses.length);
    return Response.json({accounts:addresses.reverse().map(address => states.get(address))});
  }});
  const {items} = await reader.page();
  const saved = new Map([[items[0].id, Uint8Array.of(0)]]);
  const cache = {get:async key => saved.get(key.at(-1)), put:async (key, data) => saved.set(key.at(-1), data)};
  const loaded = await reader.drawings(items, cache);
  assert.deepEqual(loaded.map(item => item.bytes[0]), items.map((_, i) => i));
  await reader.drawings(items, cache);
  assert.deepEqual(batches, [50,2]);
  assert.deepEqual(methods, []);
  saved.clear();
  states.get(rows[1].address).data_boc = states.get(rows[0].address).data_boc;
  await assert.rejects(reader.drawings(items.slice(0,2), cache), /Item does not match/);
  assert.deepEqual(methods, ['get_nft_data']);
  assert(saved.has(items[0].id) && !saved.has(items[1].id));
});

test('only hash-verified artwork is cached; cache failures never block chain reads', async () => {
  let reads = 0, stored, bytes = art;
  const cell = c => ['cell', {bytes:c.endCell().toBoc().toString('base64')}];
  const address = a => cell(beginCell().storeAddress(Address.parse(a)));
  const reader = createReader(config, {wait:async () => {}, fetcher:async (url,{body}) => {
    if (!body) return Response.json({nft_items:[row]});
    assert.equal(JSON.parse(body).method, 'get_nft_data');
    reads++;
    return Response.json({ok:true,result:{exit_code:0,stack:[
      ['num','-1'], ['num',row.index], address(config.vimmersAddress), address(owner),
      cell(beginCell().storeBuffer(Buffer.from(bytes))),
    ]}});
  }});
  const [item] = (await reader.page()).items;
  const cache = {get:async () => stored, put:async (key, data) => { stored = data; }};
  const drawing = async (row, store) => (await reader.drawings([row], store))[0];
  assert.deepEqual((await drawing(item, cache)).bytes, art);
  assert.deepEqual(stored, art);
  const changed = {...item, ownerKey:'changed'};
  assert.equal((await drawing(changed, cache)).ownerKey, 'changed');
  assert.equal(reads, 1);
  stored = Uint8Array.of(9);
  await drawing(item, cache);
  assert.equal(reads, 2);
  const disabled = async () => { throw Error('storage disabled'); };
  await drawing(item, {get:disabled,put:disabled});
  assert.equal(reads, 3);
  bytes = Uint8Array.of(4);
  stored = undefined;
  await assert.rejects(drawing(item, cache), /does not match/);
  assert.equal(stored, undefined);
});

test('previews require a confirmed claim and hash-verified item bytes', async () => {
  let status = 1, bytes = art;
  const cell = builder => ['cell', {bytes:builder.endCell().toBoc().toString('base64')}];
  const address = value => cell(beginCell().storeAddress(Address.parse(value)));
  const reader = createReader(config, { wait:async () => {}, fetcher:async (_, {body}) => {
    const { method, stack } = JSON.parse(body);
    if (method === 'claim_status') return result(status);
    if (method === 'get_nft_address_by_index') {
      assert.deepEqual(stack, [['num',row.index]]);
      return Response.json({ok:true,result:{exit_code:0,stack:[address(row.address)]}});
    }
    assert.equal(method, 'get_nft_data');
    return Response.json({ok:true,result:{exit_code:0,stack:[
      ['num','-1'], ['num',row.index], address(config.vimmersAddress), address(owner),
      cell(beginCell().storeBuffer(Buffer.from(bytes))),
    ]}});
  }});
  const read = () => reader.previewBytes(BigInt(row.index));
  assert.equal(await read(), null);
  status = 2;
  assert.deepEqual(await read(), art);
  bytes = Uint8Array.of(9);
  await assert.rejects(read(), /on-chain ID/);
});

test('mint preflight rejects pending and completed claims before quoting a retry', async () => {
  for (const status of [1, 2]) {
    const reader = createReader(config, { fetcher: async (_url, { body }) => {
      assert.equal(JSON.parse(body).method, 'claim_status');
      return result(status);
    } });
    await assert.rejects(reader.prepareMint(Uint8Array.of(1), 'bad name'), {mintCode:'INVALID_NAME'});
    await assert.rejects(reader.prepareMint(Uint8Array.of(1), 'compass_needle'), {
      message:/already has an on-chain claim/, mintCode:'DRAWING_CLAIMED',
    });
  }
});

test('rate limits retry the same index page with backoff', async () => {
  let calls = 0;
  const delays = [];
  const reader = createReader(config, { now: () => 0, wait: async delay => delays.push(delay), fetcher: async () => {
    if (++calls < 3) return new Response(null, { status: 429 });
    return Response.json({nft_items:[]});
  } });
  assert.equal((await reader.page(100)).done, true);
  assert.equal(calls, 3);
  assert.deepEqual(delays, [1500, 3000]);
});

test('recovery and offer reads go straight to the contract without protocol requests', async () => {
  const methods = [];
  const reader = createReader(config, { wait:async () => {}, fetcher:async (_url,{body}) => {
    const {method} = JSON.parse(body);
    methods.push(method);
    if (methods.length === 1) throw Error('offline');
    return result(0);
  }});
  await assert.rejects(reader.market({id:hash}), /offline/);
  await reader.confirmedMint(1n);
  assert.deepEqual(methods, ['get_nft_address_by_index','claim_status']);
  assert.throws(() => createReader({...config,network:'unknown'}), /Unsupported TON network/);
});

test('mainnet uses the matching RPC, index and friendly address flags', async () => {
  const reader = createReader({...config,network:'mainnet',rpc:undefined}, {wait:async()=>{},fetcher:async (url,{method}) => {
    if (method === 'GET') {
      assert.equal(new URL(url).origin,'https://toncenter.com');
      return Response.json({nft_items:[row]});
    }
    assert.equal(url,'https://toncenter.com/api/v2/runGetMethod');
    return result(0);
  }});
  const {items} = await reader.page(0);
  assert.equal(Address.parseFriendly(items[0].address).isTestOnly,false);
  await reader.confirmedMint(1n);
  assert.throws(()=>createReader({...config,network:'mainnet',rpc:'https://testnet.toncenter.com/api/v2/runGetMethod'}),/does not match/);
  assert.throws(()=>createReader({...config,network:'mainnet',vimmersAddress:Address.parse(config.vimmersAddress).toString({testOnly:true})}),/does not match/);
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
  assert.throws(() => readDrawing(beginCell().storeUint(2, 8).storeRef(byte).storeRef(byte).endCell()), /Invalid drawing cell/);
  assert.throws(() => readDrawing(beginCell().storeBit(1).endCell()), /Invalid drawing cell/);
});
