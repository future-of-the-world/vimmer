import test from 'node:test';
import assert from 'node:assert/strict';
import { beginCell } from '@ton/core';
import { createReader, readDrawing } from './vimmers-reader.mjs';

const config = { vimmersAddress: `0:${'f'.repeat(64)}`, network: 'testnet', rpc: 'https://rpc.invalid' };
const result = num => Response.json({ ok: true, result: { exit_code: 0, stack: [['num', num.toString()]] } });

test('Vimmers browsing pages by full-width ID; pending claims count toward the page', async () => {
  const start = 1n << 255n;
  const end = start + 2n;
  const seen = [];
  const reader = createReader(config, { wait: async () => {}, fetcher: async (_url, { body }) => {
    const { method, stack } = JSON.parse(body);
    const id = BigInt(stack[0][1]);
    seen.push([method, id]);
    if (method === 'next_claim_id') return result(id === end ? -1n : id === -1n ? start : id + 1n);
    assert.equal(method, 'claim_status');
    return result(1);
  } });
  assert.deepEqual(await reader.page(), { items: [], cursor: end, pending: 3, done: false });
  assert.deepEqual(await reader.page(end), { items: [], cursor: end, pending: 0, done: true });
  assert.deepEqual(seen.filter(([method]) => method === 'next_claim_id').map(([, id]) => id), [-1n, start, start + 1n, end]);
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

test('rate limits retry without resetting the hash cursor; backwards cursors fail', async () => {
  let calls = 0;
  const delays = [];
  const reader = createReader(config, { now: () => 0, wait: async delay => delays.push(delay), fetcher: async () => {
    if (++calls < 3) return new Response(null, { status: 429 });
    return result(3n);
  } });
  await assert.rejects(reader.page(4n), /Invalid Vimmers cursor/);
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
