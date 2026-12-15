import test from 'node:test';
import assert from 'node:assert/strict';
import { Address, beginCell } from '@ton/core';
import { createHash } from 'node:crypto';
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
  assert.deepEqual((await reader.drawing(item, cache)).bytes, art);
  assert.deepEqual(stored, art);
  const changed = {...item, ownerKey:'changed'};
  assert.equal((await reader.drawing(changed, cache)).ownerKey, 'changed');
  assert.equal(reads, 1);
  stored = Uint8Array.of(9);
  await reader.drawing(item, cache);
  assert.equal(reads, 2);
  const disabled = async () => { throw Error('storage disabled'); };
  await reader.drawing(item, {get:disabled,put:disabled});
  assert.equal(reads, 3);
  bytes = Uint8Array.of(4);
  stored = undefined;
  await assert.rejects(reader.drawing(item, cache), /does not match/);
  assert.equal(stored, undefined);
});

test('mint preflight rejects pending and completed claims before quoting a retry', async () => {
  for (const status of [1, 2]) {
    const reader = createReader(config, { fetcher: async (_url, { body }) => {
      assert.equal(JSON.parse(body).method, 'claim_status');
      return result(status);
    } });
    await assert.rejects(reader.prepareMint(Uint8Array.of(1), 'compass_needle'), /already has an on-chain claim/);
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

test('rejects a gallery configured for the pre-market protocol', async () => {
  const reader = createReader(config, {fetcher:async (_url,{body}) => {
    assert.equal(JSON.parse(body).method,'get_protocol');
    return result(1);
  }});
  await assert.rejects(reader.verifyProtocol(),/Unsupported TON testnet collection/);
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
