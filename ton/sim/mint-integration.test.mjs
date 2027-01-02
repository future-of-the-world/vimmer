import { test } from 'node:test';
import { database } from './discovery-db.mjs';
import { indexPayments, verifyDeliveries } from '../worker/payment-index.mjs';
import { mintRequest } from '../worker/mint-request.mjs';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { internal } from '@ton/sandbox';
import { createChain } from './chain.mjs';
import { Address, Cell, loadStateInit, toNano } from '@ton/core';
import { authorize } from '../protocol/collection-registry.mjs';
import { readTargets } from '../protocol/mint-pricing.mjs';
import { setItemTemplateBody } from '../protocol/client.mjs';
import { plan as makePlan, deploymentOptions } from '../cli/testnet.mjs';
import { verifyGallery } from '../cli/testnet-deploy-verify.mjs';
import { createReader } from '../chain/vimmers-reader.mjs';
import { nodeEngine } from '../build/data-engine.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { canvasBudget, maxMintBoc } from '../protocol/drawing-validator.mjs';

async function fixture(t) {
  const chain = await createChain();
  chain.now = 1900000000;
  const [admin, treasury, artist] = await Promise.all(['admin', 'treasury', 'artist'].map(n => chain.treasury(n)));
  const str = x => x.address.toString({ testOnly: true });
  const dir = mkdtempSync(join(tmpdir(), 'vimmer-collection-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  async function replay(wallet, messages) {
    for (const m of messages) {
      const result = await wallet.send({
        to: Address.parse(m.address),
        value: BigInt(m.amount),
        init: m.stateInit ? loadStateInit(Cell.fromBase64(m.stateInit).beginParse()) : undefined,
        body: m.payload ? Cell.fromBase64(m.payload) : undefined,
      });
      for (const tx of result.transactions) assert.equal(tx.description.aborted, false);
    }
  }
  const plan = (args, options) =>
    makePlan(args, {
      getState: async address => ({
        state: 'active',
        code: (await chain.getContract(address)).accountState.state.code.toBoc().toString('base64'),
      }),
      read: async (address, method) =>
        (await chain.runGetMethod(Address.parse(address), method)).stack.map(x =>
          x.type === 'int' ? x.value : x.cell,
        ),
      ...options,
    });
  const command = ['plan-collection', str(treasury), str(admin), '128', '0.2'];
  assert.throws(() => deploymentOptions([...command, '--send']), /unsigned/);
  await assert.rejects(plan(command, { network: 'mainnet' }), /testnet-only/);
  const { contracts, transaction } = await plan(command);
  await replay(admin, transaction.messages);
  const { collection, controller } = contracts;
  await replay(admin, (await plan(['plan-authorize', collection.address, controller.address])).transaction.messages);
  const bundle = join(dir, 'gallery.mjs');
  const env = {
    ...process.env,
    VIMMER_TON_NETWORK: 'testnet',
    VIMMER_TON_VIMMERS_ADDRESS: collection.address,
    VIMMER_TON_COLLECTION_CODE_HASH: collection.codeHash,
  };
  delete env.VIMMER_TON_RPC;
  execFileSync(process.execPath, ['build-vimmers.mjs', bundle], { cwd: new URL('../build', import.meta.url), env });
  const source = readFileSync(bundle, 'utf8');
  const config = JSON.parse(/^const VIMMER_TON_CONFIG = (.+);\n/.exec(source)[1]);
  assert.equal(config.controllerCodeHash, controller.codeHash);
  const rpc = {
    async getState(address) {
      const account = await chain.getContract(address);
      return { state: 'active', code: account.accountState.state.code.toBoc().toString('base64') };
    },
    async getMethod(address, method, stack = []) {
      const args = Array.isArray(stack)
        ? stack.map(([type, value]) =>
            type === 'num' ? { type: 'int', value: BigInt(value) } : { type: 'cell', cell: Cell.fromBase64(value) },
          )
        : [];
      const result = await chain.runGetMethod(address, method, args);
      return result.stack.map(x =>
        x.type === 'int' ? ['num', x.value.toString()] : [x.type, { bytes: x.cell.toBoc().toString('base64') }],
      );
    },
  };
  assert.equal(await verifyGallery(source, rpc), 'testnet');
  const transport = {
    validatorPlan: canvasEngine().validator_plan,
    drawingId: canvasEngine().drawing_id,
    wait: async () => {},
    fetcher: async (url, { body }) => {
      if (!body)
        return Response.json({
          ok: true,
          result: await rpc.getState(Address.parse(new URL(url).searchParams.get('address'))),
        });
      const { address, method, stack } = JSON.parse(body);
      return Response.json({
        ok: true,
        result: { exit_code: 0, stack: await rpc.getMethod(Address.parse(address), method, stack) },
      });
    },
  };
  const reader = createReader(config, transport);
  assert.equal(reader.prepareOffer, undefined);
  const engine = canvasEngine();
  const prepare = async (data, handle, client = reader) =>
    client.prepareMint(data, handle, engine.validate_mint_vma(data, canvasBudget.bytes, canvasBudget.strokes));
  return {
    plan,
    chain,
    admin,
    artist,
    treasury,
    str,
    dir,
    contracts,
    collection,
    controller,
    prepare,
    reader,
    rpc,
    source,
    config,
    transport,
    replay,
  };
}

test('unsigned collection plans, verified gallery quotes, NFT reads and preview use the same sandbox contracts', async t => {
  const {
    plan,
    chain,
    admin,
    artist,
    treasury,
    str,
    dir,
    contracts,
    collection,
    controller,
    prepare,
    reader,
    rpc,
    source,
    config,
    transport,
    replay,
  } = await fixture(t);
  await assert.rejects(
    verifyGallery(source, {
      ...rpc,
      getMethod: (address, method, args) =>
        method === 'get_registry_code'
          ? [
              ['num', '0'],
              ['num', '0'],
            ]
          : rpc.getMethod(address, method, args),
    }),
    /Unexpected initializer/,
  );
  const workerRole = [
    ['num', '1'],
    ['num', '0'],
    ['num', '0'],
    ['num', '0'],
  ];
  await assert.rejects(
    verifyGallery(source, {
      ...rpc,
      getMethod: (address, method, args) => (method === 'get_pool' ? workerRole : rpc.getMethod(address, method, args)),
    }),
    /primary Validator/,
  );
  const bytes = Buffer.from('564d4101e0', 'hex');
  const file = join(dir, 'test.vma');
  writeFileSync(file, bytes);
  const misrouted = createReader(config, {
    ...transport,
    fetcher: (url, opts) =>
      opts.body && JSON.parse(opts.body).method === 'get_pool'
        ? Response.json({ ok: true, result: { exit_code: 0, stack: workerRole } })
        : transport.fetcher(url, opts),
  });
  await assert.rejects(prepare(bytes, 'Cat', misrouted), { mintCode: 'CONTROLLER_MISMATCH' });
  const drain = ['plan-drain', controller.address, '1', '1'];
  await replay(admin, (await plan(drain)).transaction.messages);
  await assert.rejects(prepare(bytes, 'Cat'), { mintCode: 'MINT_PAUSED' });
  await assert.rejects(verifyGallery(source, rpc), /draining/);
  await replay(admin, (await plan(['plan-drain', controller.address, '2', '0'])).transaction.messages);
  const quote = await prepare(bytes, 'Cat');
  const tariff = async pricing => [
    (await rpc.getMethod(Address.parse(pricing), 'get_quote'))[5][1],
    (await rpc.getMethod(Address.parse(collection.address), 'get_item_cells'))[0][1],
  ];
  const cli = await plan([
    'plan-mint',
    controller.address,
    '3',
    contracts.pricing.address,
    '1',
    '0.2',
    ...(await tariff(contracts.pricing.address)),
    'Cat',
    file,
  ]);
  assert.equal(cli.contracts.drawingId, '0xb1514998da2f2cc03a07d778c48309d6aa09a44b3ffcef24f9b26e2ba505d77f');
  assert.equal(quote.id, BigInt(cli.contracts.drawingId));
  assert.deepEqual(quote.message, cli.transaction.messages[0]);
  await assert.rejects(
    plan([
      'plan-mint',
      controller.address,
      '3',
      contracts.pricing.address,
      '1',
      '0.3',
      ...(await tariff(contracts.pricing.address)),
      'Cat',
      file,
    ]),
    /Stale mint quote/,
  );
  await assert.rejects(
    plan(['plan-set-pricing', controller.address, contracts.validator.address]),
    /pricing code hash/,
  );
  await assert.rejects(plan(['plan-authorize', collection.address, contracts.pricing.address]), /controller code hash/);
  await replay(artist, [quote.message]);
  const result = await reader.confirmedMint(quote.id);
  assert.equal(result.handle, 'Cat');
  assert.equal((await chain.getContract(Address.parse(result.address))).balance, quote.storage);
  const update = [
    'plan-policy',
    contracts.pricing.address,
    str(treasury),
    '0.2',
    '0',
    '25',
    '0.005',
    '0.005',
    '0.005',
    '0.012',
    '0.005',
    '0.015',
    '0.015',
  ];
  const targets = ['1.2', '0.3', '0.1', '0.2', '0.08', '70', '15', '120'];
  await assert.rejects(plan([...update, ...targets.slice(0, 5), '101', '10', '100']), /Invalid replenishment/);
  await replay(admin, (await plan([...update, ...targets])).transaction.messages);
  await replay(admin, (await plan(update)).transaction.messages);
  const terms = await rpc.getMethod(Address.parse(contracts.pricing.address), 'get_quote');
  assert.equal(BigInt(terms[4][1]), toNano('0.062'));
  assert.deepEqual(readTargets(Cell.fromBase64(terms[8][1].bytes)), {
    collection: toNano('1.2'),
    controller: toNano('0.3'),
    validator: toNano('0.1'),
    workers: toNano('0.2'),
    pricing: toNano('0.08'),
    threshold: 70,
    margin: 15,
    registryYears: 120,
  });
  const adjusted = await prepare(Buffer.from('564d4101e2', 'hex'), 'Dog');
  assert.equal(adjusted.storage * 4n, quote.storage);
  await assert.rejects(plan([...update.slice(0, -1), '1']), /exceeds/);
  assert.equal(result.ownerKey, artist.address.toRawString());
  assert.deepEqual(Buffer.from(result.bytes), bytes);
  assert.deepEqual(Buffer.from(await reader.previewBytes(quote.id)), bytes);
  await assert.rejects(prepare(bytes, 'Dog'), /claim/);
  const second = Buffer.from('564d4101e2', 'hex');
  await assert.rejects(prepare(second, 'cat'), /name/);
  const replacement = await plan([
    'plan-controller',
    collection.address,
    str(admin),
    contracts.validator.address,
    str(treasury),
    '0.3',
  ]);
  await replay(admin, replacement.transaction.messages);
  const next = replacement.contracts.controller.address;
  await replay(admin, (await plan(['plan-authorize', collection.address, next])).transaction.messages);
  const changed = await prepare(second, 'Dog');
  assert.equal(changed.message.address, replacement.contracts.pricing.address);
  assert.equal(changed.price, toNano('0.3'));
  await assert.rejects(
    prepare(second, 'Dog', createReader({ ...config, controllerCodeHash: 'wrong' }, transport)),
    /Unexpected/,
  );
  await replay(artist, [changed.message]);
  assert.equal((await reader.confirmedMint(quote.id)).address, result.address);

  // Skipped rows with long coordinates straddle cell and leaf boundaries.
  // Vary only the start to compare native subtree sharing with high entropy.
  const wideStrokes = 8192; // 14 bytes per row; keep both fixtures within the byte budget.
  function drawing(irregular) {
    const bytes = [86, 77, 65, 1, 224];
    for (let i = 1; i < wideStrokes; i++) {
      const x = irregular ? createHash('sha256').update(String(i)).digest().readUInt32LE() % 2 ** 30 : 2 ** 28;
      bytes.push(255, 129, 128, 2); // extended position, skip 16,384 rows
      for (let n of [x, 2 ** 28]) {
        while (n >= 128) {
          bytes.push(128 + (n % 128));
          n = Math.floor(n / 128);
        }
        bytes.push(n);
      }
    }
    return Buffer.from(bytes);
  }
  const wide = drawing(false);
  writeFileSync(file, wide);
  const large = await prepare(wide, 'Wide');
  const args = [
    'plan-mint',
    next,
    '1',
    replacement.contracts.pricing.address,
    '1',
    '0.3',
    ...(await tariff(replacement.contracts.pricing.address)),
    'Wide',
    file,
  ];
  const single = await plan(args);
  writeFileSync(file, Buffer.from('564d4102e0', 'hex'));
  await assert.rejects(plan(args), /not VMA version 1/);
  assert.deepEqual(single.transaction.messages, [large.message]);
  const size = Cell.fromBase64(large.message.payload).toBoc({ idx: true }).length;
  assert(size <= maxMintBoc);
  const before = await artist.getBalance();
  await replay(artist, [large.message]);
  assert.deepEqual(Buffer.from(await reader.previewBytes(large.id)), wide);
  const wideItem = await reader.confirmedMint(large.id);
  assert.equal(wideItem.handle, 'Wide');
  const account = await chain.getContract(Address.parse(wideItem.address));
  assert.equal(account.balance, large.storage);
  assert(account.account.account.storageStats.used.cells < BigInt(Math.ceil(wide.length / 127)));
  assert.equal(large.storage, account.account.account.storageStats.used.cells * BigInt(args[6]));

  // Read actual installed data, including the shared subtrees in Wide.
  const accounts = [],
    rows = [];
  for (const nft of [result, wideItem]) {
    const { code, data } = (await chain.getContract(Address.parse(nft.address))).accountState.state;
    const hashes = { code_hash: code.hash().toString('base64'), data_hash: data.hash().toString('base64') };
    accounts.unshift({
      ...hashes,
      address: nft.address,
      status: 'active',
      code_boc: code.toBoc().toString('base64'),
      data_boc: data.toBoc().toString('base64'),
    });
    rows.push({
      ...hashes,
      address: nft.address,
      init: true,
      index: String(BigInt('0x' + nft.id)),
      collection_address: collection.address,
      owner_address: nft.ownerKey,
      content: { name: nft.handle },
    });
  }
  const requests = [];
  let hint = { name: 'wide', id: wideItem.id };
  const gallery = createReader(config, {
    ...transport,
    fetcher: async (url, options) => {
      const req = new URL(url, 'https://vimmer.dev');
      if (req.pathname === '/api/search') {
        requests.push(req.search);
        return Response.json({ rows: [hint], more: false });
      }
      requests.push(req.pathname);
      if (options.body) return transport.fetcher(url, options);
      return Response.json(req.pathname.endsWith('/nft/items') ? { nft_items: rows } : { accounts });
    },
  });
  const items = (await gallery.page()).items;
  const cache = { get: async () => undefined, put: async () => {} };
  const loaded = await gallery.drawings(items, cache);
  assert.deepEqual(
    loaded.map(item => Buffer.from(item.bytes)),
    [bytes, wide],
  );
  assert.deepEqual(requests, ['/api/v3/nft/items', '/api/v3/accountStates']);
  // A stale index owner must not override a fresher getter result.
  items[0].ownerKey = admin.address.toRawString();
  const refreshed = await gallery.drawings(items, cache);
  assert.equal(refreshed[0].ownerKey, artist.address.toRawString());
  assert.equal(requests.length, 6); // One batch and three getters for Cat alone.

  const find = (prefix, after, signal = new AbortController().signal) => gallery.search(prefix, after, cache, signal);
  const found = await find('wi');
  assert.deepEqual(requests.slice(6), ['?q=wi', '/api/v3/accountStates']);
  assert.equal(found.after, null);
  assert.equal(found.items[0].handle, 'Wide');
  assert.equal(found.items[0].address, wideItem.address);
  assert.equal(found.items[0].ownerKey, artist.address.toRawString());
  assert.deepEqual(Buffer.from(found.items[0].bytes), wide);
  await assert.rejects(find('wi', 'wide'), /Invalid search result/);
  hint = { name: 'wrong', id: wideItem.id };
  await assert.rejects(find('wr'), /Search name does not match/);
  hint = { name: 'cat', id: result.id };
  accounts.length = 0;
  assert.equal((await find('c')).items[0].handle, 'Cat');
  assert.equal(requests.at(-1), '/api/v2/runGetMethod');
  const aborted = new AbortController();
  aborted.abort();
  const prior = requests.length;
  await assert.rejects(find('c', null, aborted.signal), { name: 'AbortError' });
  assert(!requests.slice(prior).includes('/api/v3/accountStates'));
  t.diagnostic(
    `${wide.length} bytes, ${wideStrokes} strokes, ${size} BOC bytes: ${before - (await artist.getBalance()) - large.price} nanotons above mint fee`,
  );

  // Irregular coordinates: even a smaller source can exceed the BOC budget.
  const rejected = drawing(true);
  assert(rejected.length < wide.length);
  writeFileSync(file, rejected);
  await assert.rejects(plan(args), { mintCode: 'MESSAGE_TOO_LARGE' });
  await assert.rejects(prepare(rejected, 'Scatter'), { mintCode: 'MESSAGE_TOO_LARGE' });
});

test('changing Item code with the same cell count blocks payment and refunds an earlier quote', async t => {
  const { plan, chain, admin, artist, contracts, collection, controller, prepare, reader, rpc, source, replay } =
    await fixture(t);
  const bytes = Buffer.from('564d4101e0', 'hex');
  const quote = await prepare(bytes, 'Cat');
  const to = Address.parse(collection.address);
  const original = (await chain.runGetMethod(to, 'get_item_template')).stackReader.readCell();
  const cells = async () => (await chain.runGetMethod(to, 'get_item_cells')).stackReader.readNumber();
  const before = await cells();
  const change = async template => {
    const { transactions } = await admin.send({ to, value: toNano('0.05'), body: setItemTemplateBody(template) });
    assert(transactions.every(tx => !tx.description.aborted));
  };
  await change(new Cell({ refs: original.refs }));
  assert.equal(await cells(), before);
  await assert.rejects(prepare(bytes, 'Cat'), /Unexpected Item template/);
  await assert.rejects(verifyGallery(source, rpc), /Unexpected Item template/);
  await assert.rejects(plan(['plan-authorize', collection.address, controller.address]), /Unexpected Item template/);
  const { transactions } = await artist.send({
    to: Address.parse(contracts.pricing.address),
    value: BigInt(quote.message.amount),
    body: Cell.fromBase64(quote.message.payload),
  });
  assert(transactions.some(tx => tx.inMessage?.info.dest.equals(to) && tx.description.computePhase.exitCode === 416));
  assert.equal(
    transactions.filter(
      tx => tx.inMessage?.info.dest.equals(artist.address) && tx.inMessage.info.value?.coins === quote.price,
    ).length,
    1,
  );
  assert.equal(
    (await chain.runGetMethod(Address.parse(controller.address), 'get_escrow')).stackReader.readBigNumber(),
    0n,
  );
  await change(original);
  await replay(artist, [(await prepare(bytes, 'Cat')).message]);
  assert.deepEqual(Buffer.from(await reader.previewBytes(quote.id)), bytes);
});

test('wallet history identifies the submitted attempt, refund and actual winner without a saved draft', async t => {
  const {
    plan,
    chain,
    admin,
    artist,
    treasury,
    str,
    contracts,
    collection,
    prepare,
    reader,
    config,
    transport,
    replay,
  } = await fixture(t);
  const payer = artist.address.toRawString();
  const bytes = Buffer.from('564d4101e0', 'hex'),
    other = Buffer.from('564d4101e2', 'hex');
  const competitor = await chain.treasury('competitor');
  const freshReader = records =>
    createReader(config, {
      ...transport,
      engine: nodeEngine(),
      fetcher: async (url, options) => {
        if (!url.includes('/getTransactions')) return transport.fetcher(url, options);
        const wallet = Address.parse(new URL(url).searchParams.get('address'));
        assert(wallet.equals(artist.address));
        const result =
          records ??
          (await chain.getTransactions(wallet, { limit: 32 })).map(t => ({ data: t.raw.toBoc().toString('base64') }));
        return Response.json({ ok: true, result });
      },
    });
  const engine = canvasEngine();
  const submit = async (data, name, token) => {
    const work = engine.validate_mint_vma(data, canvasBudget.bytes, canvasBudget.strokes);
    const prepared = await reader.prepareMint(data, name, work, token);
    assert.equal(prepared.tracking.token, token);
    return prepared;
  };
  const tracked = quote => ({ payer, ...quote.tracking, amount: quote.message.amount, price: quote.price });
  const drawing = await submit(bytes, 'First', 'aa');
  const name = await submit(other, 'fIRST', 'bb');
  const win = await prepare(bytes, 'First');
  await replay(competitor, [win.message]);
  await replay(artist, [drawing.message, name.message]);
  // Stop at the second quote: the first receipt has already arrived.
  // Omitting arbitrary intervening transactions would leave a gap.
  const history = await chain.getTransactions(artist.address, { limit: 32 });
  const payment = history.find(tx =>
    tx.outMessages.values().some(m => m.body.bits.length >= 32 && m.body.beginParse().preloadUint(32) === 0x514d494e),
  );
  const payments = history.filter(tx => tx.lt <= payment.lt).map(tx => ({ data: tx.raw.toBoc().toString('base64') }));
  await assert.rejects(freshReader([payments[0], payments[0]]).discoverMints(payer), /Incomplete wallet history/);
  const pending = freshReader(payments);
  assert.equal((await pending.mintOutcome(name.id, tracked(name))).state, 'submitted');
  assert.equal((await pending.mintOutcome(drawing.id, tracked(drawing))).state, 'drawing');
  assert.equal((await pending.discoverMints(payer)).length, 2);
  const recovered = freshReader();
  const attempts = await recovered.discoverMints(payer);
  assert.equal(attempts.length, 2);
  assert.deepEqual(Buffer.from(attempts[0].bytes), other);
  assert.equal(attempts[0].handle, 'fIRST');
  assert.equal((await recovered.mintOutcome(name.id, tracked(name))).state, 'name');
  const lost = await recovered.mintOutcome(drawing.id, tracked(drawing));
  assert.equal(lost.state, 'drawing');
  assert.equal(lost.item.ownerKey, competitor.address.toRawString());
  assert.equal(await recovered.mintOutcome(name.id, { ...tracked(name), token: 'ff' }), null);
  await assert.rejects(recovered.mintOutcome(name.id, { ...tracked(name), price: 1n }), /refund amount/);
  const again = await submit(other, 'Free', 'cc');
  await replay(artist, [again.message]);
  const after = freshReader();
  const success = await after.mintOutcome(again.id, tracked(again));
  assert.equal(success.state, 'minted');
  assert.equal(success.item.ownerKey, payer);
  assert.equal((await after.discoverMints(payer)).length, 1);
  const stale = await submit(Buffer.from('564d4101e4', 'hex'), 'Stale', 'dd');
  await replay(
    admin,
    (await plan(['plan-policy', contracts.pricing.address, str(treasury), '0.3', '0'])).transaction.messages,
  );
  await replay(artist, [stale.message]);
  assert.equal((await freshReader().mintOutcome(stale.id, tracked(stale))).state, 'declined');
  const bounced = await submit(Buffer.from('564d4101e4', 'hex'), 'Bounced', 'ee');
  await replay(admin, (await plan(['plan-drain', contracts.controller.address, '1', '1'])).transaction.messages);
  const { message } = bounced;
  const refusal = await artist.send({
    to: Address.parse(message.address),
    body: Cell.fromBase64(message.payload),
    value: BigInt(message.amount),
  });
  assert(refusal.transactions.some(t => t.description.computePhase.exitCode === 416));
  assert.equal((await freshReader().mintOutcome(bounced.id, tracked(bounced))).state, 'declined');
  const next = await plan([
    'plan-controller',
    collection.address,
    str(admin),
    contracts.validator.address,
    str(treasury),
    '0.4',
  ]);
  await replay(admin, next.transaction.messages);
  await replay(
    admin,
    (await plan(['plan-authorize', collection.address, next.contracts.controller.address])).transaction.messages,
  );
  assert.equal((await freshReader().mintOutcome(drawing.id, tracked(drawing))).state, 'drawing');
  assert.equal((await freshReader().discoverMints(payer)).length, 2);
  assert.equal(await freshReader([]).mintOutcome(again.id, tracked(again)), null);
  await assert.rejects(freshReader([{}]).mintOutcome(again.id, tracked(again)), /Invalid wallet/);

  // Replay actual messages from the retired route, not a user-provided wallet history.
  const db = database(t);
  const policy = { pricing: contracts.pricing.address, controller: contracts.controller.address };
  const releases = {
    mintPolicies: [{ controller: next.contracts.controller.address, pricing: next.contracts.pricing.address }, policy],
  };
  function messageRow(m) {
    if (m?.info.type !== 'internal') return null;
    const hash = m.info.createdLt.toString();
    return {
      hash,
      created_lt: hash,
      created_at: m.info.createdAt,
      source: m.info.src.toRawString(),
      destination: m.info.dest.toRawString(),
      value: String(m.info.value.coins),
      bounced: m.info.bounced,
      opcode:
        m.body.bits.length >= 32 ? '0x' + m.body.beginParse().preloadUint(32).toString(16).padStart(8, '0') : null,
      message_content: { body: m.body.toBoc().toString('base64') },
    };
  }
  for (const role of ['controller', 'pricing']) {
    const target = Address.parse(policy[role]);
    const txs = (await chain.getTransactions(target, { limit: 100 })).map(tx => ({
      account: target.toRawString(),
      finality: 'finalized',
      description: tx.description,
      in_msg: messageRow(tx.inMessage),
      out_msgs: tx.outMessages.values().map(messageRow).filter(Boolean),
    }));
    for (let i = 0; i < 2; i++) await indexPayments(db, releases, engine.drawing_id, role, target.toRawString(), txs);
  }
  const outcome = async token =>
    (await (await mintRequest(releases, db, { operation: 'outcome', payer, token })).json())?.state;
  assert.equal(await outcome('aa'), 'submitted');
  const received = (await chain.getTransactions(artist.address, { limit: 100 }))
    .map(t => messageRow(t.inMessage))
    .filter(Boolean);
  await verifyDeliveries(db, async (path, params) => {
    if (path === 'messages')
      return JSON.stringify({
        messages: received.map(m => ({ ...m, in_msg_tx_hash: m.hash, out_msg_tx_hash: 'sent' })),
      });
    const hash = params.get('hash');
    return JSON.stringify({
      transactions: [
        {
          account: payer,
          finality: 2,
          description: { aborted: false },
          hash,
          in_msg: received.find(m => m.hash === hash),
        },
      ],
    });
  });
  assert.equal(await outcome('cc'), 'submitted');
  const register = (id, handle, lt) =>
    db
      .prepare('INSERT INTO registered_items(id,name,owner,registered_lt) VALUES(?,?,?,?)')
      .bind(id.toString(16).padStart(64, '0'), handle, payer, String(lt).padStart(20, '0'))
      .run();
  register(drawing.id, 'First', 1);
  assert.equal(await outcome('aa'), 'drawing');
  assert.equal(await outcome('bb'), 'name');
  register(again.id, 'Free', db.prepare("SELECT lt FROM payment_receipts WHERE token='cc'").first().lt);
  assert.equal(await outcome('bb'), 'name');
  assert.equal(await outcome('cc'), 'minted');
  assert.equal(db.prepare("SELECT recovery FROM payment_quotes WHERE token='cc'").first().recovery, null);
  const retry = await (await mintRequest(releases, db, { operation: 'recover', payer })).json();
  assert(retry.some(q => q.token === 'bb' && q.bytes === other.toString('base64')));
  assert(!retry.some(q => q.token === 'cc'));
  assert.equal(await outcome('dd'), 'declined');
  assert.equal(await outcome('ee'), 'declined');
  db.prepare("UPDATE payment_receipts SET amount='1' WHERE token='aa'").run();
  assert.equal(await outcome('aa'), 'submitted');
});

test('only geometry Validators can take new mints across service rotations', async t => {
  const {
    plan,
    chain,
    admin,
    artist,
    treasury,
    str,
    collection,
    prepare,
    reader,
    rpc,
    source,
    config,
    transport,
    replay,
  } = await fixture(t);
  const roles = ['controller', 'pricing', 'validator'];
  const state = async address => {
    const account = await chain.getContract(address);
    if (account.accountState?.type === 'active') return rpc.getState(address);
    return { state: 'uninitialized', last_transaction_id: { lt: '0' } };
  };
  const read = async (address, method, args = []) =>
    (await chain.runGetMethod(Address.parse(address), method, args)).stack.map(x =>
      x.type === 'int' ? x.value : x.cell,
    );
  const options = { getState: state, read };
  const action = async (...args) =>
    replay(admin, (await plan(['plan-' + args[0], ...args.slice(1)], options)).transaction.messages);
  const services = (instance, release) => [
    'plan-services',
    collection.address,
    str(admin),
    str(treasury),
    '0.2',
    instance,
    release,
  ];
  const deploy = async (instance, release) => {
    const deployment = await plan(services(instance, release), options);
    const group = deployment.contracts;
    assert.equal(deployment.transaction.messages.length, 3);
    const before = await admin.getBalance();
    await replay(admin, deployment.transaction.messages);
    const cost = before - (await admin.getBalance());
    assert(cost > toNano('0.7') && cost < toNano('0.75'));
    t.diagnostic(release + ' instance ' + instance + ': ' + cost + ' nanounits for three services, including funding');
    for (const role of roles) {
      const account = await state(Address.parse(group[role].address));
      assert.equal(Cell.fromBase64(account.code).hash().toString('hex'), group[role].codeHash);
      assert.equal((await read(group[role].address, 'get_instance'))[0], BigInt(instance));
    }
    const [revision, , fee, paused, reserve, , years, funding] = await read(group.pricing.address, 'get_quote');
    assert.equal(revision, 1n);
    assert.deepEqual([fee, paused, reserve, years], [toNano('0.2'), 0n, toNano('0.05'), 100n]);
    assert.equal((await read(group.controller.address, 'get_escrow'))[0], 0n);
    const [worker] = await read(group.validator.address, 'get_worker', [{ type: 'int', value: 1n }]);
    return { ...group, worker: worker.beginParse().loadAddress(), funding };
  };

  const a = services('11', 'HEAD');
  assert.throws(() => deploymentOptions([...a, '--send']), /unsigned/);
  await assert.rejects(plan(a, { network: 'mainnet' }), /testnet-only/);
  await assert.rejects(plan(services('0', 'HEAD'), options), /nonzero/);
  await assert.rejects(plan(services('12', '448a395'), options), /Unapproved/);
  await assert.rejects(plan(services('12', 'branch'), options), /Git commit hash/);
  await assert.rejects(plan(a, { getState: async () => ({ state: 'frozen' }) }), /Incompatible Collection/);
  // Reproduce a pre-existing route directly. Current tools must not
  // authorize it, even though monitoring still recognizes the release.
  const install = async group =>
    replay(admin, [
      {
        address: collection.address,
        amount: toNano('0.1'),
        payload: authorize(Address.parse(group.controller.address)).toBoc().toString('base64'),
      },
    ]);
  const legacy = await deploy('10', '52d0192');
  await assert.rejects(action('authorize', collection.address, legacy.controller.address), /geometry identity/);
  await install(legacy);
  assert.equal(await verifyGallery(source, rpc), 'testnet');
  const bytes = Buffer.from('564d4101e0', 'hex');
  await assert.rejects(prepare(bytes, 'Test'), /does not support VMA 1 geometry identity/);
  // A version byte alone does not establish the identity scheme.
  const byteId = await deploy('9', 'c4fcc2c');
  await assert.rejects(action('authorize', collection.address, byteId.controller.address), /geometry identity/);
  await install(byteId);
  await assert.rejects(prepare(bytes, 'Test'), /does not support VMA 1 geometry identity/);
  const first = await deploy('11', 'HEAD');
  await assert.rejects(action('set-validator', byteId.controller.address, first.validator.address), /fresh collection/);
  await assert.rejects(action('authorize', collection.address, first.controller.address), /fresh collection/);
  // No drawing was ever registered on the two synthetic historical routes.
  await install(first);
  assert.equal(await verifyGallery(source, rpc), 'testnet');
  const restricted = createReader({ ...config, controllerCodeHash: 'wrong' }, transport);
  await assert.rejects(prepare(bytes, 'Test', restricted), { mintCode: 'CONTROLLER_MISMATCH' });
  const larger = Buffer.concat([bytes, Buffer.alloc(8192)]);
  await prepare(larger, 'Larger');
  const one = await prepare(bytes, 'Original');
  await replay(artist, [one.message]);
  const original = await reader.confirmedMint(one.id);

  async function replace(old, next, index) {
    // Saturate the primary with paused sandbox iterators, then cross the
    // cutover with an actual worker checkpoint. No off-chain permit list.
    const queued = async quote =>
      chain.sendMessageIter(
        internal({
          from: artist.address,
          to: Address.parse(quote.message.address),
          value: BigInt(quote.message.amount),
          body: Cell.fromBase64(quote.message.payload),
        }),
        { allowParallel: true },
      );
    const hold = async (quote, expected) => {
      const it = await queued(quote);
      for (;;) {
        const tx = (await it.next()).value;
        assert(tx && !tx.description.aborted);
        const body = tx.outMessages.get(0)?.body;
        if (body && body.bits.length >= 32 && body.beginParse().preloadUint(32) === 0x5343414e) {
          assert(tx.inMessage.info.dest.equals(expected));
          return it;
        }
      }
    };
    const primary = await prepare(Buffer.concat([bytes, Buffer.alloc(1023 + index, 16)]), 'Primary' + index);
    const held = [];
    for (let i = 0; i < 32; i++) held.push(await hold(primary, Address.parse(old.validator.address)));
    const drawing = Buffer.concat([bytes, Buffer.alloc(1050 + index, 16)]);
    const delegated = await prepare(drawing, 'Delegated' + index);
    const worker = await hold(delegated, old.worker);
    await action('drain', old.controller.address, '1', '1');
    await action('handover', collection.address, old.controller.address, next.controller.address);
    await action('policy', old.pricing.address, str(treasury), '0.2', '1');
    assert.equal(await verifyGallery(source, rpc), 'testnet');
    const fresh = await prepare(Buffer.from([86, 77, 65, 1, 224 + 2 * index]), 'Fresh' + index);
    assert(Address.parse(fresh.message.address).equals(Address.parse(next.pricing.address)));
    await replay(artist, [fresh.message]);
    for (const it of [worker, held.pop()]) {
      let paid = 0;
      for await (const tx of it) {
        assert(!tx.description.aborted);
        if (tx.inMessage.info.dest.equals(treasury.address)) {
          assert.equal(tx.inMessage.info.value.coins, toNano('0.16'));
          paid++;
        }
      }
      assert.equal(paid, 1);
    }
    assert.deepEqual(Buffer.from(await reader.previewBytes(delegated.id)), drawing);
    chain.now += 3600;
    for (const it of held) {
      let refunds = 0;
      for await (const tx of it) {
        assert(!tx.description.aborted);
        const msg = tx.inMessage;
        if (msg.body.bits.length >= 32 && msg.body.beginParse().preloadUint(32) === 0x52454a32) {
          assert(msg.info.dest.equals(artist.address));
          assert.equal(msg.info.value.coins, toNano('0.2'));
          refunds++;
        }
      }
      assert.equal(refunds, 1);
    }
    assert.equal((await read(old.controller.address, 'get_escrow'))[0], 0n);
    for (const role of roles) {
      const target = await chain.getContract(Address.parse(next[role].address));
      const before = target.balance;
      await action('retire', old[role].address, next[role].address);
      assert(target.balance > before + toNano('0.05'));
      const [successor] = await read(old[role].address, 'get_successor');
      assert(successor.beginParse().loadAddress().equals(target.address));
    }
    assert.equal((await chain.getContract(old.worker)).balance, toNano('0.005'));
    assert.equal((await reader.confirmedMint(one.id)).address, original.address);
    assert.deepEqual(Buffer.from(await reader.previewBytes(one.id)), bytes);
  }

  const second = await deploy('12', 'HEAD');
  for (const role of ['pricing', 'validator']) {
    await assert.rejects(
      plan(['plan-set-' + role, second.controller.address, first.controller.address], options),
      new RegExp('Unexpected ' + role + ' code hash'),
    );
  }
  await replace(first, second, 1);
  await prepare(larger, 'Larger');
  await assert.rejects(plan(a, options), /on-chain activity/);
  const third = await deploy('13', 'HEAD');
  for (const role of roles) {
    assert.equal(first[role].codeHash, third[role].codeHash);
    // The routed Controller and geometry Validator are both new releases.
    // Pricing alone retains the original compiled code.
    assert.equal(legacy[role].codeHash === second[role].codeHash, role === 'pricing');
    assert.equal(new Set([first, second, third].map(g => g[role].address)).size, 3);
  }
  assert(first.funding.equals(third.funding));
  assert.equal(new Set([first, second, third].map(g => g.worker.toRawString())).size, 3);
  await replace(second, third, 2);
  await prepare(larger, 'Larger');
  assert.equal((await read(third.controller.address, 'get_escrow'))[0], 0n);
});
