import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { internal } from '@ton/sandbox';
import { createChain } from '../sim/chain.mjs';
import { beginCell, Cell, contractAddress, Dictionary, toNano } from '@ton/core';
import { code } from '../cli/testnet.mjs';
import { artwork } from './drawing-item.mjs';
import { initializer, page, lookup } from '../sim/registry-fixture.mjs';
import { registryData, authorize, setPreview, resume } from './collection-registry.mjs';
import { nominateAdminBody, acceptAdminBody, setItemTemplateBody } from './client.mjs';

const [item, registry] = await Promise.all(['mint/item', 'mint/collection'].map(code));
const hash = data => BigInt('0x' + createHash('sha256').update(data).digest('hex'));
const nameKey = name => BigInt('0x' + beginCell().storeStringTail(name.toLowerCase()).endCell().hash().toString('hex'));
const arg = value => ({ type: 'int', value });
const setup = async (network = 'testnet') => {
  const chain = await createChain();
  chain.now = 1900000000;
  const [admin, controller, owner] = await Promise.all(['admin', 'controller', 'owner'].map(n => chain.treasury(n)));
  const init = {
    code: registry,
    data: registryData(admin.address, controller.address, item, initializer, page, network),
  };
  const to = contractAddress(0, init);
  await admin.send({ to, init, value: toNano('1') });
  const send = async (wallet, body, exit = 0, dest = to) => {
    const { transactions } = await wallet.send({ to: dest, value: toNano('0.3'), body });
    const tx = transactions.find(t => t.inMessage?.info.dest.equals(dest));
    assert.equal(tx.description.computePhase.exitCode, exit);
    assert.equal(tx.description.aborted, exit !== 0);
    return transactions;
  };
  const read = async (method, ...args) => (await chain.runGetMethod(to, method, args)).stackReader;
  const status = async id => Number(await lookup(chain, to, id));
  const resolve = key => lookup(chain, to, key, true);
  const address = async id => (await read('get_nft_address_by_index', arg(id))).readAddress();
  const make = (bytes, name = 'Cat', wrong = false) => {
    const { descriptor, content } = artwork(bytes, name);
    const id = hash(bytes);
    const key = nameKey(name);
    const issue = beginCell()
      .storeUint(0x49535355, 32)
      .storeUint(1, 64)
      .storeUint(id, 256)
      .storeAddress(owner.address)
      .storeUint(key, 256)
      .storeUint(5, 16)
      .storeCoins(6_496_300n)
      .storeRef(descriptor)
      .storeRef(wrong ? beginCell().endCell() : content)
      .endCell();
    const body = beginCell()
      .storeUint(0x49534654, 32)
      .storeUint(1, 64)
      .storeUint(id, 256)
      .storeAddress(owner.address)
      .storeBit(false)
      .storeRef(issue)
      .endCell();
    return { id, key, body, name };
  };
  return { chain, admin, controller, owner, send, read, status, address, make, to, resolve };
};

async function image(read, id) {
  const result = await read('get_nft_content', arg(id), {
    type: 'cell',
    cell: beginCell().storeStringTail('Cat').endCell(),
  });
  const metadata = result.readCell().beginParse();
  assert.equal(metadata.loadUint(8), 0);
  const fields = metadata.loadDict(Dictionary.Keys.BigUint(256), Dictionary.Values.Cell());
  const image = fields.get(hash('image')).beginParse();
  assert.equal(image.loadUint(8), 0);
  return image.loadStringTail();
}

test('fresh collections publish image metadata on the matching preview subdomain', async () => {
  for (const [network, host] of [
    ['testnet', 'preview.vimmer.dev'],
    ['mainnet', 'preview.vimmer.fun'],
  ]) {
    const { read } = await setup(network);
    assert.equal(await image(read, 0xabcn), 'https://' + host + '/' + 'abc'.padStart(64, '0') + '.webp');
  }
});

test('only the controller can issue; identities and metadata survive template and admin rotation', async () => {
  const { admin, controller, owner, send, read, status, address, make, resolve } = await setup();
  const bytes = Buffer.from('564d4101e0', 'hex');
  const { body, id, key } = make(bytes);
  // The Validator payload is not an issuance request, even with a template ref.
  const issue = body.refs[0];
  await send(controller, issue, 413);
  await send(
    controller,
    beginCell().storeSlice(issue.beginParse()).storeRef(beginCell().storeBuffer(item.hash()).endCell()).endCell(),
    413,
  );
  assert.equal(await status(id), 0);
  await send(owner, body, 413);
  await send(controller, body);
  assert.equal(await status(id), 2);
  const original = await address(id);
  for (const duplicate of [make(bytes, 'Dog'), make(Buffer.of(1), 'cAt')]) {
    const txs = await send(controller, duplicate.body);
    const result = txs
      .find(t => t.inMessage?.info.src && t.inMessage.info.dest.equals(controller.address))
      .inMessage.body.beginParse();
    assert.equal(result.loadUint(32), 0x444f4e49);
    result.skip(64 + 256);
    assert(!result.loadBit());
  }
  assert.equal(await resolve(key), id);
  const hex = id.toString(16).padStart(64, '0');
  assert.equal(await image(read, id), 'https://preview.vimmer.dev/' + hex + '.webp');
  await send(owner, setPreview('https://other.example/', '.png'), 413);
  await send(owner, nominateAdminBody(owner.address), 413);
  await send(admin, nominateAdminBody(admin.address), 416);
  await send(admin, nominateAdminBody(controller.address));
  await send(admin, nominateAdminBody(owner.address));
  await send(controller, acceptAdminBody(), 413);
  await send(owner, acceptAdminBody());
  await send(owner, acceptAdminBody(), 413);
  await send(admin, setItemTemplateBody(registry), 413);
  await send(owner, setItemTemplateBody(registry));
  await send(controller, make(Buffer.of(42), 'Other').body, 416); // no template commitment
  await send(owner, setPreview('https://other.example/', '.png'));
  assert.equal(await image(read, id), 'https://other.example/' + hex + '.png');
  assert(original.equals(await address(id)));
});

test('bounced content unlocks both identities; stale seals cannot claim a reissue', async () => {
  const { chain, controller, resolve, send, status, make, address, to } = await setup();
  const bytes = Buffer.of(1);
  const { body, id, key } = make(bytes, 'Cat', true);
  const failed = await send(controller, body);
  const first = failed.find(
    t =>
      t.inMessage?.info.src?.equals(to) &&
      t.inMessage.body.bits.length >= 32 &&
      t.inMessage.body.beginParse().preloadUint(32) === 0x494e5354,
  ).inMessage.info.dest;
  assert.equal(await status(id), 0);
  assert.equal(await resolve(key), -1n);
  await send(controller, make(bytes).body);
  assert((await address(id)).equals(first)); // Same address, distinct issuance.
  const callback = beginCell().storeUint(0x53454144, 32).storeUint(1, 64).storeUint(id, 256).endCell();
  const late = await chain.sendMessage(internal({ from: first, to, body: callback, value: toNano('0.05') }));
  assert.equal(late.transactions[0].description.computePhase.exitCode, 417);
  assert.equal(await status(id), 2);
});

const opcode = tx => tx.inMessage?.body.bits.length >= 32 && tx.inMessage.body.beginParse().preloadUint(32);

test('an unavailable page cannot be treated as an empty namespace', async t => {
  const { chain, owner, controller, make, send, status, read } = await setup();
  const first = make(Buffer.of(42));
  await send(controller, first.body);
  const route = await read('get_registry', arg(first.id), arg(0n), arg(10n));
  assert.equal(route.readBigNumber(), -1n);
  assert(route.readBoolean());
  const address = route.readAddress();
  const account = await chain.getContract(address);
  // This fixture uses a wallet as Controller. Simulate its separate
  // post-settlement payment; the real split is tested in mint-controller.
  await owner.send({ to: address, value: toNano('0.015') });
  const balance = account.balance;
  chain.now += 31536000;
  const receipt = await owner.send({ to: address, value: toNano('0.01') });
  const rent = receipt.transactions.find(tx => tx.inMessage?.info.dest.equals(address)).description.storagePhase
    .storageFeesCollected;
  assert(rent > 0n && rent < balance);
  t.diagnostic(`first drawing page: ${balance} balance, ${rent} annual rent in nanotons`);
  // Simulate an empty redeployment of the same initial state. The live
  // directory must fail closed instead of silently reinitializing it.
  const shard = account.account;
  const data = shard.account.storage.state.state.data.beginParse();
  shard.account.storage.state.state.data = beginCell()
    .storeAddress(data.loadAddress())
    .storeUint(data.loadUintBig(248), 248)
    .storeUint(0, 16)
    .storeDict(null)
    .endCell();
  account.account = shard;
  await assert.rejects(status(first.id));
  const result = await send(controller, first.body);
  assert(!result.some(t => opcode(t) === 0x494e5354));
  assert(result.some(t => opcode(t) === 0x444f4e49));
  await assert.rejects(status(first.id));
});

test('temporary duplicate probes cannot mask a settled claim or redirect a name', async () => {
  const { chain, controller, to, make, send, status, resolve } = await setup();
  const first = make(Buffer.of(1));
  await send(controller, first.body);
  for (const duplicate of [make(Buffer.of(1), 'Other'), make(Buffer.of(2), 'Cat')]) {
    const iter = await chain.sendMessageIter(
      internal({ from: controller.address, to, createdAt: chain.now, body: duplicate.body, value: toNano('0.3') }),
      { allowParallel: true },
    );
    assert(!(await iter.next()).value.description.aborted);
    assert.equal(await status(first.id), 2);
    assert.equal(await resolve(first.key), first.id);
    for await (const tx of iter) assert(!tx.description.aborted);
  }
  assert.equal(await status(hash(Buffer.of(2))), 0);
});

test('bounded in-flight locks release their slots after settlement', async () => {
  const { chain, controller, to, make, send, status } = await setup();
  const streams = [];
  for (let i = 0; i < 128; i++) {
    const { body } = make(Buffer.of(i), 'Test' + i);
    const iter = await chain.sendMessageIter(
      internal({ from: controller.address, to, createdAt: chain.now, body, value: toNano('0.3') }),
      { allowParallel: true },
    );
    assert(!(await iter.next()).value.description.aborted);
    streams.push(iter);
  }
  const next = make(Buffer.of(128), 'Test128');
  await send(controller, next.body, 412);
  assert.equal(await status(next.id), 0);
  for (const iter of streams) for await (const tx of iter) assert(!tx.description.aborted);
  await send(controller, next.body);
  for (let i = 0; i <= 128; i++) assert.equal(await status(hash(Buffer.of(i))), 2);
});

test('a packed directory with 34,814 page markers can commit two new paths without losing neighboring bits', async () => {
  const { chain, to, controller, make, read, send, status, resolve } = await setup();
  let claim;
  for (let i = 0; i < 10000; i++) {
    const candidate = make(Buffer.from('packed' + i), 'Packed');
    if (((candidate.id >> 246n) & 255n) === 255n) {
      claim = candidate;
      break;
    }
  }
  assert(claim);
  const groups = Dictionary.empty(Dictionary.Keys.BigUint(240), Dictionary.Values.BigUint(256));
  const full = (1n << 256n) - 1n;
  for (const [first, end] of [
    [8n, 16n],
    [128n, 256n],
  ])
    for (let k = first; k < end; k++) groups.set(k, full);
  for (const [ns, key] of [
    [2n, claim.id],
    [3n, claim.key],
  ]) {
    const path = (ns << 10n) | (key >> 246n);
    groups.set(path >> 8n, full ^ (1n << (path & 255n)));
  }
  // Seed only the directory. Both actual writes must create fresh pages.
  const root = await chain.getContract(to),
    shard = root.account;
  const data = shard.account.storage.state.state.data,
    settings = data.refs[0],
    routing = settings.refs[3];
  const routes = beginCell()
    .storeRef(routing.refs[0])
    .storeRef(routing.refs[1])
    .storeBits(routing.bits.substring(0, 256))
    .storeDict(groups)
    .storeUint(groups.size, 16)
    .endCell();
  const updated = new Cell({ bits: settings.bits, refs: [...settings.refs.slice(0, 3), routes] });
  shard.account.storage.state.state.data = new Cell({ bits: data.bits, refs: [updated] });
  root.account = shard;
  const neighbor = async () => {
    const r = await read('get_registry', arg(claim.id ^ (1n << 246n)), arg(0n), arg(10n));
    r.readBigNumber();
    return r.readBoolean();
  };
  assert(await neighbor());
  await send(controller, claim.body);
  assert.equal(await status(claim.id), 2);
  assert.equal(await resolve(claim.key), claim.id);
  assert(await neighbor());
  const stored = root.accountState.state.data.refs[0].refs[3].beginParse();
  stored.skip(256);
  stored.loadRef();
  stored.loadRef();
  const pages = stored.loadDict(Dictionary.Keys.BigUint(240), Dictionary.Values.BigUint(256));
  assert.equal(stored.loadUint(16), 136);
  assert.equal(pages.size, 136);
  assert(pages.values().every(bits => bits === full));
});

test('draft reservations count physical cells and release after failed installation', async () => {
  const { chain, to, controller, make, send, status } = await setup();
  // Simulate an authenticated replacement Validator with a larger payload
  // than its reported dataCells. The deliberately wrong content bounces.
  const tree = (size, index = 0) => {
    const b = beginCell().storeUint(index, 32);
    if (size > 1) {
      const left = Math.floor(size / 2);
      b.storeRef(tree(left, index + 1));
      if (size > left + 1) b.storeRef(tree(size - left - 1, index + 1 + left));
    }
    return b.endCell();
  };
  const payload = tree(1998);
  const streams = [];
  for (let i = 0; i < 20; i++) {
    const { body } = make(Buffer.of(i), 'Large' + i);
    const issue = body.refs[0];
    const large = new Cell({ bits: issue.bits, refs: [beginCell().endCell(), payload] });
    const iter = await chain.sendMessageIter(
      internal({
        from: controller.address,
        to,
        createdAt: chain.now,
        body: new Cell({ bits: body.bits, refs: [large] }),
        value: toNano('3'),
      }),
      { allowParallel: true },
    );
    assert(!(await iter.next()).value.description.aborted);
    streams.push(iter);
  }
  const root = await chain.getContract(to);
  const reserved = () =>
    root.accountState.state.data
      .beginParse()
      .skip(64 + 1 + 64 + 8)
      .loadUint(16);
  assert.equal(reserved(), 40000);
  const next = make(Buffer.of(200), 'Next');
  await send(controller, next.body, 412);
  assert.equal(await status(next.id), 0);
  for (const iter of streams)
    for await (const tx of iter) if (tx.inMessage?.info.dest.equals(to)) assert(!tx.description.aborted);
  assert.equal(reserved(), 0);
  await send(controller, next.body);
  assert.equal(await status(next.id), 2);
});

test('interrupted registry writes keep both locks and resume once after rotation', async () => {
  for (const stop of [1, 2]) {
    const { chain, admin, controller, owner, make, to, send, status, resolve, address } = await setup();
    const { body, key, id } = make(Buffer.of(42));
    const iter = await chain.sendMessageIter(
      internal({ from: controller.address, to, createdAt: chain.now, body, value: toNano('0.3') }),
      { allowParallel: true },
    );
    let writes = 0,
      ack;
    for await (const tx of iter) {
      assert(!tx.description.aborted);
      if (opcode(tx) === 0x50414745 && ++writes === stop) {
        ack = tx.outMessages.get(0);
        break;
      }
    }
    assert.equal(writes, stop);
    assert.equal(await status(id), 1);
    assert.equal(await resolve(key), id);
    const original = await address(id);
    await send(controller, make(Buffer.of(42), 'Other').body, 411);
    await send(controller, make(Buffer.of(43), 'CAT').body, 411);
    await send(owner, ack.body, 413);
    await send(admin, resume(id), 413);
    await send(admin, authorize(admin.address));
    const finished = await send(owner, resume(id));
    assert(finished.every(t => !t.description.aborted));
    assert.equal(
      finished.filter(t => opcode(t) === 0x444f4e49 && t.inMessage.info.dest.equals(controller.address)).length,
      1,
    );
    assert.equal(await status(id), 2);
    assert.equal(await resolve(key), id);
    assert(original.equals(await address(id)));
    const late = await chain.sendMessage(ack);
    assert(!late.transactions.some(t => opcode(t) === 0x444f4e49));
  }
});

test('concurrent last-slot writes descend without migrating a full name page', async t => {
  const { chain, controller, owner, make, to, send, status, resolve, read } = await setup();
  const first = make(Buffer.of(1));
  await send(controller, first.body);
  const pageFor = async (key, width) => {
    const route = await read('get_registry', arg(key), arg(-1n), arg(BigInt(width)));
    assert.equal(route.readBigNumber(), -1n);
    assert(route.readBoolean());
    return route.readAddress();
  };
  const parent = await pageFor(first.key, 10);
  const account = await chain.getContract(parent);
  const shard = account.account;
  // Seed the existing sandbox page just below the production threshold.
  // Keep the real first record, code, path and Collection address.
  const data = shard.account.storage.state.state.data.beginParse();
  const collection = data.loadAddress(),
    path = data.loadUintBig(248);
  assert.equal(data.loadUint(16), 1);
  const entries = data.loadDict(Dictionary.Keys.BigUint(256), Dictionary.Values.BigUint(55 + 256));
  const prefix = first.key >> 246n;
  for (let i = 0; i < 15998; i++) entries.set((prefix << 246n) | (hash('seed' + i) >> 10n), hash('id' + i));
  shard.account.storage.state.state.data = beginCell()
    .storeAddress(collection)
    .storeUint(path, 248)
    .storeUint(entries.size, 16)
    .storeDict(entries)
    .endCell();
  shard.account.storage.balance.coins = toNano('48');
  account.account = shard;
  const claims = [];
  for (let i = 0; claims.length < 2; i++) {
    const name = 'same' + i;
    if (nameKey(name) >> 246n === prefix) claims.push(make(Buffer.of(2 + claims.length), name));
  }
  const streams = await Promise.all(
    claims.map(({ body }) =>
      chain.sendMessageIter(
        internal({ from: controller.address, to, createdAt: chain.now, body, value: toNano('0.3') }),
        { allowParallel: true },
      ),
    ),
  );
  while (streams.length) {
    for (const iter of [...streams]) {
      const { done, value: tx } = await iter.next();
      if (done) streams.splice(streams.indexOf(iter), 1);
      else assert(!tx.description.aborted, `op ${opcode(tx)} exit ${tx.description.computePhase.exitCode}`);
    }
  }
  for (const { key, id } of [first, ...claims]) {
    assert.equal(await resolve(key), id);
    assert.equal(await status(id), 2);
  }
  const child = await pageFor(claims[1].key, 14);
  assert(!child.equals(parent));
  // A replay must identify the child that actually received the name,
  // not its full parent, even after the Collection drops the pending job.
  const resumed = await send(owner, resume(claims[1].id));
  const result = resumed.find(t => opcode(t) === 0x444f4e49).inMessage.body.beginParse();
  result.skip(32 + 64 + 256);
  const pages = result.loadMaybeRef().beginParse();
  pages.loadAddress();
  assert(pages.loadAddress().equals(child));
  const duplicate = await send(controller, make(Buffer.of(4), claims[1].name).body);
  assert(duplicate.some(t => opcode(t) === 0x444f4e49));
  assert.equal(await status(hash(Buffer.of(4))), 0);
  const cells = account.account.account.storageStats.used.cells;
  assert(cells > 32000n && cells < 32500n);
  chain.now += 31536000;
  const topup = await owner.send({ to: parent, value: toNano('5') });
  const rent = topup.transactions.find(tx => tx.inMessage?.info.dest.equals(parent)).description.storagePhase
    .storageFeesCollected;
  assert(rent > 0n && rent < toNano('48'));
  t.diagnostic(`full page: ${cells} cells, annual rent ${rent} nanotons`);
  assert.equal(await resolve(first.key), first.id);
});

test('lost acknowledgement after rotation returns to the original controller without replacing content', async () => {
  const { chain, controller, admin, owner, send, status, make, address, to } = await setup();
  const { body, id } = make(randomBytes(4097));
  const iter = await chain.sendMessageIter(
    internal({ from: controller.address, to, createdAt: chain.now, body, value: toNano('0.3') }),
    { allowParallel: true },
  );
  assert(!(await iter.next()).value.description.aborted);
  const original = await address(id);
  for await (const tx of iter) {
    if (tx.inMessage?.info.dest.equals(original)) break;
  }
  assert.equal(await status(id), 1);
  await send(owner, authorize(owner.address), 413);
  await send(admin, authorize(admin.address));
  await send(controller, body, 413);
  chain.now += 3601;
  const result = await send(owner, resume(id));
  assert.equal(await status(id), 2);
  assert(result.some(t => t.inMessage?.info.dest.equals(controller.address)));
  assert(original.equals(await address(id)));
});
