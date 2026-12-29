import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { createChain } from '../sim/chain.mjs';
import { beginCell, contractAddress, toNano } from '@ton/core';
import { code } from '../cli/testnet.mjs';
import { giftBody } from './client.mjs';
import { readDrawing } from '../chain/vimmers-reader.mjs';
import { artwork, identity, seal, activate } from './drawing-item.mjs';

const [itemCode, initializer] = await Promise.all(['mint/item', 'mint/initializer'].map(code));
const fixture = async (bytes, width) => {
  const chain = await createChain();
  chain.now = 1900000000; // Do not charge a second of rent during transfer assertions.
  const [collection, alice, bob] = await Promise.all(['collection', 'alice', 'bob'].map(n => chain.treasury(n)));
  const id = BigInt('0x' + createHash('sha256').update(bytes).digest('hex'));
  const { content, descriptor } = artwork(bytes, 'Test', width);
  const init = { code: initializer, data: identity(collection.address, id) };
  const install = (issuance, tree, key = id) =>
    activate(issuance, key, alice.address, toNano('0.08'), itemCode, descriptor, tree);
  const to = contractAddress(0, init);
  const get = async (method, ...args) =>
    (
      await chain.runGetMethod(
        to,
        method,
        args.map(value => ({ type: 'int', value: BigInt(value) })),
      )
    ).stackReader;
  async function send(wallet, body, expected = 0, deploy = false) {
    const receipt = await wallet.send({ to, body, value: toNano('0.1'), init: deploy ? init : undefined });
    const tx = receipt.transactions.find(t => t.inMessage?.info.dest.equals(to));
    assert.equal(tx.description.computePhase.exitCode, expected);
    assert.equal(tx.description.aborted, expected !== 0);
    return tx.description.computePhase.gasUsed;
  }
  return { chain, to, collection, alice, bob, id, content, get, send, install };
};

test('a complete authorized tree seals on deployment; transfers cannot rewrite it', async () => {
  const { collection, alice, bob, id, content, get, send, install } = await fixture(Buffer.from('564d4101e0', 'hex'));
  const initial = install(7, content);
  await send(collection, initial, 0, true);
  await send(collection, initial, 414);
  await send(bob, giftBody(bob.address, bob.address, 1), 413);
  await send(alice, giftBody(bob.address, alice.address, 2));
  await send(collection, seal(7, id)); // lost acknowledgement
  const nft = await get('get_nft_data');
  assert.equal(nft.readNumber(), -1);
  assert.equal(nft.readBigNumber(), id);
  assert(nft.readAddress().equals(collection.address));
  assert(nft.readAddress().equals(bob.address));
  assert.equal(nft.readCell().beginParse().loadStringTail(), 'Test');
});

test('standard static-data and ownership callbacks preserve query IDs and forward payloads', async () => {
  const { chain, to, collection, alice, bob, id, content, send, install } = await fixture(
    Buffer.from('564d4101e0', 'hex'),
  );
  await send(collection, install(7, content), 0, true);
  const request = beginCell().storeUint(0x2fcb26a2, 32).storeUint(19, 64).endCell();
  const info = await bob.send({ to, body: request, value: toNano('0.1') });
  const bodyFor = (receipt, dest) =>
    receipt.transactions
      .find(t => t.inMessage?.info.src?.equals(to) && t.inMessage.info.dest.equals(dest))
      .inMessage.body.beginParse();
  const data = bodyFor(info, bob.address);
  assert.equal(data.loadUint(32), 0x8b771735);
  assert.equal(data.loadUint(64), 19);
  assert.equal(data.loadUintBig(256), id);
  assert(data.loadAddress().equals(collection.address));
  const before = (await chain.getContract(to)).balance;
  const transfer = beginCell()
    .storeUint(0x5fcc3d14, 32)
    .storeUint(20, 64)
    .storeAddress(bob.address)
    .storeAddress(alice.address)
    .storeMaybeRef(null)
    .storeCoins(toNano('0.01'))
    .storeBit(true)
    .storeRef(beginCell().storeStringTail('gift').endCell())
    .endCell();
  const sent = await alice.send({ to, body: transfer, value: toNano('0.1') });
  const assigned = bodyFor(sent, bob.address);
  assert.equal(assigned.loadUint(32), 0x05138d91);
  assert.equal(assigned.loadUint(64), 20);
  assert(assigned.loadAddress().equals(alice.address));
  assert(assigned.loadBit());
  assert.equal(assigned.loadRef().beginParse().loadStringTail(), 'gift');
  const excess = bodyFor(sent, alice.address);
  assert.equal(excess.loadUint(32), 0xd53276db);
  assert.equal(excess.loadUint(64), 20);
  assert.equal((await chain.getContract(to)).balance, before);
});

test('no upload or early activation; only the committed root can be installed', async () => {
  const { chain, to, collection, alice, bob, id, content, get, send, install } = await fixture(randomBytes(4097));
  await send(collection, beginCell().endCell(), 0, true);
  await send(bob, install(7, content), 413);
  await send(collection, install(7, content, id ^ 1n), 410);
  await send(collection, install(7, beginCell().endCell()), 410);
  await send(alice, seal(7, id), 413);
  await send(alice, giftBody(bob.address, alice.address, 1), 413);
  await assert.rejects(get('get_nft_data'));
  await send(collection, install(7, content));
  assert((await chain.getContract(to)).accountState.state.code.equals(itemCode));
  await send(collection, seal(6, id), 417);
  assert.equal((await get('get_nft_data')).readNumber(), -1);
});

test('the byte range ABI is independent of packing, leaf alignment and ownership', async t => {
  const bytes = randomBytes(32769);
  for (const width of [1016, 4064, 16256]) {
    const { chain, to, collection, alice, bob, id, content, get, send, install } = await fixture(bytes, width);
    await send(collection, install(7, content), 0, true);
    const gas = await send(alice, giftBody(bob.address, alice.address, 3));
    const info = await get('get_drawing_info');
    assert.equal(info.readBigNumber(), id);
    assert.equal(info.readCell().beginParse().loadStringTail(), 'Test');
    assert.equal(info.readNumber(), bytes.length);
    for (const [offset, length] of [
      [0, 1],
      [126, 2],
      [width - 1, 16384],
      [0, 16384],
      [16384, 16384],
      [32768, 1],
    ]) {
      const out = (await get('get_drawing_bytes', offset, length)).readCell();
      assert.deepEqual(Buffer.from(readDrawing(out, length)), bytes.subarray(offset, offset + length));
    }
    for (const args of [
      [-1, 1],
      [0, 0],
      [0, 16385],
      [32768, 2],
    ])
      await assert.rejects(get('get_drawing_bytes', ...args));
    const { cells } = (await chain.getContract(to)).account.account.storageStats.used;
    t.diagnostic(`leaf span ${width}: ${cells} cells, transfer gas ${gas}`);
  }
});
