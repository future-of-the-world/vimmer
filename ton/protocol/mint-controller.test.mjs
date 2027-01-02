import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { nodeEngine } from '../build/data-engine.mjs';
import { engineBindings } from '../worker/engine-bindings.mjs';
import assert from 'node:assert/strict';
import { createShardAccount, internal } from '@ton/sandbox';
import { createChain } from '../sim/chain.mjs';
import { Address, beginCell, Cell, contractAddress, Dictionary, storeShardAccount, toNano } from '@ton/core';
import { code, plan as makePlan } from '../cli/testnet.mjs';
import {
  canvasBudget,
  contentTree,
  expireScan,
  submission as pack,
  validatorData,
  validationAllowance,
  validationCells,
} from './drawing-validator.mjs';
import { actionAllowance, reclaimBody, setValidatorBody } from './client.mjs';
import { initializer, page, lookup } from '../sim/registry-fixture.mjs';
import { registryData, authorize, resume } from './collection-registry.mjs';
import { controllerData } from './mint-controller.mjs';
import { acceptQuote, pricingData, policy, itemStorage, defaultFunding, defaultTargets } from './mint-pricing.mjs';
import { readDrawing } from '../chain/vimmers-reader.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { accountHealth, monitor } from '../chain/collection-monitor.mjs';

const [item, registry, service, checker, pricer] = await Promise.all(
  ['mint/item', 'mint/collection', 'mint/controller', 'mint/validator', 'mint/pricing'].map(code),
);
const engine = canvasEngine();
const dot = Buffer.from('564d4101e0', 'hex');
const allowance = bytes =>
  validationAllowance(
    engine.validator_plan,
    bytes,
    engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes),
  );
function hash(bytes) {
  try {
    return BigInt('0x' + Buffer.from(engine.drawing_id(bytes)).toString('hex'));
  } catch {
    return 0n;
  } // malformed inputs still need a candidate ID to reach the Validator
}
const submission = (bytes, controller, options) => pack(bytes, controller, { id: hash(bytes), ...options });
const price = toNano('0.2');
const arg = value => ({ type: 'int', value });
const op = tx => tx.inMessage?.body.bits.length >= 32 && tx.inMessage.body.beginParse().preloadUint(32);
const rejected = receipt => receipt.transactions.find(t => op(t) === 0x52454a32)?.inMessage.info.value.coins;
const setup = async () => {
  const chain = await createChain();
  chain.now = 1900000000;
  const [admin, alice, bob, treasury] = await Promise.all(
    ['admin', 'alice', 'bob', 'treasury'].map(n => chain.treasury(n)),
  );
  async function deploy(code, data) {
    const init = { code, data },
      to = contractAddress(0, init);
    const amount = code.equals(checker) ? '0.35' : code.equals(pricer) ? '0.1' : code.equals(service) ? '0.25' : '0.4';
    await admin.send({ to, init, value: toNano(amount) });
    return to;
  }
  const collection = await deploy(
    registry,
    registryData(admin.address, new Address(0, Buffer.alloc(32)), item, initializer, page, 'testnet'),
  );
  const validator = await deploy(checker, validatorData(42, admin.address));
  const pricing = await deploy(pricer, pricingData(admin.address, treasury.address, price));
  const controller = await deploy(service, controllerData(collection, admin.address, validator, pricing));
  const send = (from, body, to = controller, value = toNano('0.1')) => from.send({ to, value, body });
  await send(admin, authorize(controller), collection);
  const read = async (to, method, ...args) => (await chain.runGetMethod(to, method, args)).stackReader;
  const status = async bytes => Number(await lookup(chain, collection, hash(bytes)));
  const escrow = async () => (await read(controller, 'get_escrow')).readBigNumber();
  const mint = async (bytes = dot, handle = 'Dot', revision = 1, route = 1, budget) => {
    const request = submission(bytes, controller, { handle, revision, route });
    if (budget === undefined) {
      const quote = (await chain.runGetMethod(pricing, 'get_quote')).stack;
      const codeCells = (await read(collection, 'get_item_cells')).readBigNumber();
      budget = allowance(bytes) + itemStorage(request, quote[5].value, codeCells);
    }
    return send(alice, request, pricing, price + budget);
  };
  const queued = async (bytes = dot) => {
    const iter = await chain.sendMessageIter(
      internal({
        from: alice.address,
        to: pricing,
        value: price + allowance(bytes),
        body: submission(bytes, controller, { handle: 'Dot', revision: 1, route: 1 }),
      }),
      { allowParallel: true },
    );
    assert(!(await iter.next()).value.description.aborted);
    return iter;
  };
  return {
    chain,
    admin,
    alice,
    bob,
    treasury,
    collection,
    controller,
    validator,
    pricing,
    send,
    mint,
    read,
    status,
    escrow,
    queued,
    deploy,
  };
};

function success(receipt) {
  for (const tx of receipt.transactions) {
    assert(
      !tx.description.aborted,
      `op ${op(tx)?.toString(16)}: ${tx.description.computePhase.exitCode}, action ${tx.description.actionPhase?.resultCode}`,
    );
  }
}
test('monitor counts only elapsed price intervals and distinguishes debt, missing and frozen accounts', () => {
  const admin = new Address(0, Buffer.alloc(32, 1));
  const shard = createShardAccount({ code: checker, data: validatorData(1, admin), balance: toNano('0.06') });
  const account = shard.account;
  const cell = () => beginCell().store(storeShardAccount(shard)).endCell();
  account.storageStats = { ...account.storageStats, lastPaid: 100, used: { cells: 2n, bits: 4n }, duePayment: 3n };
  const prices = [
    { since: 0, cell: 65536n, bit: 0n },
    { since: 50, cell: 1n, bit: 1n },
    { since: 150, cell: 2n, bit: 1n },
    { since: 250, cell: 10000n, bit: 0n },
  ];
  const inspect = () => accountHealth(nodeEngine(), cell(), account.addr, 'validator', prices, 200);
  const report = inspect();
  assert.equal(report.accruedNano, 1n); // ceil((50*6+50*8)/65536), not two rounded bills
  assert.equal(report.dueNano, 3n);
  assert.equal(report.workerPoolNano, toNano('0.02') - 4n);
  assert.equal(report.availableNano, toNano('0.04'));
  assert.equal(report.annualRentNano, 3850n);
  assert.throws(
    () => accountHealth(nodeEngine(), cell(), admin, 'validator', prices, 200),
    /Unexpected monitoring account/,
  );
  account.storage.balance.coins = 1n;
  assert.equal(inspect().availableNano, 0n);
  assert.equal(inspect().shortfallNano, 3n);
  assert.equal(inspect().coverageYears, 0);
  account.storage.state = { type: 'frozen', stateHash: 1n };
  assert.deepEqual(inspect(), { status: 'frozen', balanceNano: 1n });
  shard.account = undefined;
  assert.deepEqual(inspect(), { status: 'missing' });
});

function monitoringRpc(chain) {
  const id = { workchain: -1, shard: '-9223372036854775808', seqno: 42, root_hash: 'block' };
  const prices = chain.config.beginParse().loadDictDirect(Dictionary.Keys.Int(32), Dictionary.Values.Cell()).get(18);
  const boc = cell => cell.toBoc().toString('base64');
  const fetcher = async (url, { body }) => {
    const params = body ? JSON.parse(body) : Object.fromEntries(url.searchParams);
    const ok = result => Response.json({ ok: true, result });
    assert.equal(url.origin, 'https://testnet.toncenter.com');
    if (url.pathname.endsWith('/getMasterchainInfo')) return ok({ last: id });
    assert.equal(Number(params.seqno), 42);
    if (url.pathname.endsWith('/getBlockHeader')) return ok({ id, gen_utime: chain.now });
    if (url.pathname.endsWith('/getConfigParam')) {
      assert.equal(params.param, '18');
      return ok({ config: { bytes: boc(prices) } });
    }
    const a = Address.parse(params.address);
    if (url.pathname.endsWith('/getShardAccountCell')) {
      return ok({
        bytes: boc(
          beginCell()
            .store(storeShardAccount((await chain.getContract(a)).account))
            .endCell(),
        ),
      });
    }
    assert.equal(url.pathname, '/api/v2/runGetMethod');
    const { stack } = await chain.runGetMethod(
      a,
      params.method,
      params.stack.map(([, n]) => arg(BigInt(n))),
    );
    return ok({
      exit_code: 0,
      stack: stack.map(x => (x.type === 'int' ? ['num', String(x.value)] : [x.type, { bytes: boc(x.cell) }])),
    });
  };
  return fetcher;
}

test('monitor pins account, price and getter reads; escrow and scan reserves are not operating funds', async () => {
  const f = await setup();
  const { chain, collection, controller, validator, admin } = f;
  await holdScan(f);
  const fetcher = monitoringRpc(chain);
  const snapshot = await monitor('testnet', { engine: nodeEngine(), fetcher, wait: async () => {} });
  const report = await snapshot.collectionStatus(collection);
  assert.equal(report.mintFeeNano, price);
  assert.equal(report.health.controller.escrowNano, price);
  assert.equal(report.health.controller.recoveryNano, toNano('0.05'));
  assert.equal(
    report.health.controller.availableNano,
    (await chain.getContract(controller)).balance - price - toNano('0.05'),
  );
  const pool = await snapshot.capacity(validator);
  assert.equal(pool.health.cleanupNano, toNano('0.02'));
  assert.equal(pool.health.workerPoolNano, toNano('0.25'));
  assert.equal(pool.health.availableNano, (await chain.getContract(validator)).balance - toNano('0.27'));
  assert.deepEqual(
    pool.workers.map(w => w.health.status),
    ['uninit', 'uninit', 'uninit'],
  );
  await assert.rejects(snapshot.health(validator, 'pricing'), /code hash/);
  chain.now += 31536000;
  const later = await monitor('testnet', { engine: nodeEngine(), fetcher, wait: async () => {} });
  const health = await later.health(validator, 'validator');
  const { transactions } = await admin.send({ to: validator, value: toNano('1'), bounce: false });
  const charge = transactions.find(tx => tx.inMessage.info.dest.equals(validator)).description.storagePhase
    .storageFeesCollected;
  assert.equal(health.accruedNano, charge);
  assert.equal(health.annualRentNano, charge);
});

test('live status shares the item batch, rotates services and never publishes partial polls', async t => {
  const { chain, admin, controller, collection, pricing, treasury, next, send } = await generations();
  const config = {
    network: 'testnet',
    vimmersAddress: collection.toRawString(),
    collectionCodeHash: registry.hash().toString('hex'),
    initializer: initializer.toBoc().toString('base64'),
    mintCode: { initializer: initializer.hash().toString('hex'), item: item.hash().toString('hex') },
  };
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  for (const name of ['discovery', 'monitoring'])
    db.exec(readFileSync(new URL('../chain/' + name + '.sql', import.meta.url), 'utf8'));
  const DB = {
    prepare(sql) {
      const stmt = db.prepare(sql);
      let params = [];
      return {
        bind(...args) {
          params = args;
          return this;
        },
        all: () => ({ results: stmt.all(...params) }),
        run: () => stmt.run(...params),
      };
    },
    batch(statements) {
      statements.forEach(s => {
        s.run();
      });
    },
  };
  const rpc = monitoringRpc(chain);
  const calls = [],
    warnings = [];
  let fail = false;
  const fetcher = async (url, options) => {
    const u = new URL(url);
    calls.push(u);
    if (u.pathname.endsWith('/accountStates')) {
      const accounts = [];
      for (const key of u.searchParams.getAll('address')) {
        const { account, lastTransactionLt, lastTransactionHash } = (await chain.getContract(Address.parse(key)))
          .account;
        if (!account) continue;
        const { state, balance } = account.storage;
        if (state.type !== 'active') {
          accounts.push({ address: key, status: state.type, balance: String(balance.coins) });
          continue;
        }
        const { data, code } = state.state;
        accounts.push({
          address: key,
          status: state.type,
          balance: String(balance.coins),
          last_transaction_lt: String(lastTransactionLt),
          last_transaction_hash: lastTransactionHash.toString(16).padStart(64, '0'),
          code_hash: code.hash().toString('base64'),
          data_hash: data.hash().toString('base64'),
          data_boc: data.toBoc().toString('base64'),
          code_boc: code.toBoc().toString('base64'),
        });
      }
      return Response.json({ accounts });
    }
    if (u.pathname.endsWith('/transactions')) {
      const row = db.prepare('SELECT lt,hash FROM collection_sync').get();
      const head = (await chain.getContract(collection)).account;
      return Response.json({
        transactions: [
          {
            account: config.vimmersAddress,
            prev_trans_lt: row?.lt ?? '0',
            prev_trans_hash: row?.hash ?? '0'.repeat(64),
            lt: String(head.lastTransactionLt),
            hash: head.lastTransactionHash.toString(16).padStart(64, '0'),
            out_msgs: [],
          },
        ],
      });
    }
    if (fail && JSON.parse(options.body ?? '{}').method === 'get_worker') return new Response(null, { status: 503 });
    return rpc(url, options);
  };
  const { synchronize_collection } = nodeEngine();
  const poll = async () => {
    calls.length = 0;
    const io = engineBindings(config, { DB }, fetcher, nodeEngine());
    await synchronize_collection(
      {
        async invoke(op, raw) {
          if (op === 'warning') {
            warnings.push(raw);
            return '';
          }
          if (op === 'archive') {
            const [slot, data] = JSON.parse(raw);
            db.prepare('INSERT OR IGNORE INTO snapshots VALUES(?,?,?,?,?)').run(
              config.vimmersAddress,
              slot,
              chain.now,
              42,
              JSON.stringify(data),
            );
            return '';
          }
          return io.invoke(op, raw);
        },
      },
      JSON.stringify(config),
      chain.now,
      '',
      '[]',
    );
  };
  const read = () => db.prepare('SELECT * FROM live_status').get();
  const first = chain.now;
  await poll();
  assert.deepEqual(warnings, []);
  const original = JSON.parse(read().data);
  assert.equal(original.health.controller.balanceNano, String((await chain.getContract(controller)).balance));
  assert.equal(original.mintFeeNano, String(price));
  assert.equal(original.workers.length, 3);
  assert(!('admin' in original || 'treasury' in original));
  chain.now += 5;
  await poll();
  assert.equal(read().observed, chain.now);
  assert.equal(calls[0].searchParams.getAll('address').length, 7);
  assert.equal(calls[0].searchParams.get('include_boc'), 'false');
  assert.deepEqual(
    calls.map(c => c.pathname),
    ['/api/v3/accountStates'],
  );
  success(await send(admin, policy(treasury.address, toNano('0.4'), true), pricing, actionAllowance));
  chain.now += 5;
  await poll();
  const repriced = JSON.parse(read().data);
  assert.equal(repriced.mintFeeNano, String(toNano('0.4')));
  assert.equal(repriced.paused, true);
  assert.deepEqual(
    calls.filter(u => u.pathname.endsWith('/getShardAccountCell')).map(u => u.searchParams.get('address')),
    [pricing.toRawString()],
  );
  success(await send(admin, authorize(next.controller), collection));
  chain.now += 5;
  fail = true;
  await poll();
  assert.match(warnings.pop(), /503/);
  assert.equal(read().observed, first + 10);
  fail = false;
  await poll();
  assert.deepEqual(warnings, []);
  assert.equal(read().observed, chain.now);
  const replacement = JSON.parse(read().data);
  assert(Address.parse(replacement.controller).equals(next.controller));
  assert.equal(replacement.mintFeeNano, String(toNano('0.3')));
  assert.equal(db.prepare('SELECT count(*) n FROM snapshots').get().n, 1);
  chain.now += 900;
  await poll();
  assert.deepEqual(warnings, []);
  assert.equal(db.prepare('SELECT count(*) n FROM snapshots').get().n, 2);
  assert(!calls.some(u => u.pathname.endsWith('/getShardAccountCell')));
  assert.equal(read().observed, chain.now);
});

test('mint pays treasury once on acknowledgement, refunds duplicates and validation failures', async () => {
  const { treasury, mint, escrow, status, send, alice, collection } = await setup();
  const paid = receipt => receipt.transactions.filter(t => t.inMessage?.info.dest.equals(treasury.address));
  const first = await mint();
  success(first);
  assert.equal(await status(dot), 2);
  assert.equal(paid(first)[0].inMessage.info.value.coins, price - toNano('0.04'));
  assert.equal(paid(await send(alice, resume(hash(dot)), collection)).length, 0);
  assert.equal(rejected(await mint(dot, 'Other')), price);
  assert.equal(rejected(await mint(Buffer.from('564d4101e2', 'hex'), 'dot')), price);
  assert.equal(rejected(await mint(Buffer.from('564d410100000000', 'hex'), 'Bad', 1, 1, toNano('0.4'))), price);
  assert.equal(await escrow(), 0n);
});

test('concurrent grants pay each ordinal once; a funded page receives nothing', async () => {
  const { chain, admin, alice, controller, treasury, pricing, escrow } = await setup();
  // Only 25 years to exercise the initial tranche and the smaller marginal
  // grant with a few records. All draws and names hit the same two pages.
  const targets = { ...defaultTargets, registryYears: 25, collection: 0n };
  success(
    await admin.send({
      to: pricing,
      value: actionAllowance,
      body: policy(treasury.address, price, false, undefined, targets),
    }),
  );
  const matching = make => {
    const found = [];
    let prefix;
    for (let i = 100; found.length < 5; i++) {
      const [v, key] = make(i);
      prefix ??= key >> 246n;
      if (key >> 246n === prefix) found.push(v);
    }
    return found;
  };
  const names = matching(i => [
    'Art' + i,
    BigInt(
      '0x' +
        beginCell()
          .storeStringTail('art' + i)
          .endCell()
          .hash()
          .toString('hex'),
    ),
  ]);
  const draws = matching(i => {
    // The matching set can extend past a two-byte row length.
    const length = [];
    for (let n = 2 * i; n; n >>>= 7) length.push((n & 127) | (n >= 128 ? 128 : 0));
    const bytes = Buffer.from([86, 77, 65, 1, 192, ...length]);
    return [bytes, hash(bytes)];
  });
  const queued = i =>
    chain.sendMessageIter(
      internal({
        from: alice.address,
        to: pricing,
        value: toNano('1'),
        body: submission(draws[i], controller, { handle: names[i], route: 1, revision: 2 }),
      }),
      { allowParallel: true },
    );
  const held = [];
  for (let i = 0; i < 4; i++) {
    const it = await queued(i);
    await stopAfter(it, 0x444f4e49);
    held.push(it);
  }
  assert.equal(await escrow(), price * 4n);
  const pages = new Map();
  for (const it of held.reverse()) {
    const { transactions } = await finishStream(it);
    for (const t of transactions) {
      const msg = t.inMessage;
      if (
        msg.info.src?.equals(controller) &&
        !msg.body.bits.length &&
        !msg.info.dest.equals(alice.address) &&
        !msg.info.dest.equals(treasury.address)
      ) {
        const key = msg.info.dest.toRawString();
        pages.set(key, (pages.get(key) ?? 0n) + msg.info.value.coins);
      }
    }
  }
  assert.equal(pages.size, 2);
  const unit = ((await chain.runGetMethod(pricing, 'get_quote')).stack[5].value * 25n * 110n) / 10000n;
  for (const [raw, total] of pages) {
    const to = Address.parse(raw);
    const cells = (await chain.getContract(to)).account.account.storageStats.used.cells;
    assert.equal(total, cells * unit + 4n * 30000n);
    success(await admin.send({ to, value: toNano('1') }));
  }
  const last = await finishStream(await queued(4));
  const payout = last.transactions.find(t => t.inMessage.info.dest.equals(treasury.address));
  assert.equal(payout.inMessage.info.value.coins, price);
  assert.equal(await escrow(), 0n);
});

test('one GRAM includes all seven infrastructure allocations, with no second payout or failed-mint charge', async () => {
  const { admin, alice, chain, collection, controller, validator, pricing, treasury, send, read, escrow } =
    await setup();
  const fee = toNano('1');
  const high = {
    ...defaultTargets,
    controller: toNano('1'),
    pricing: toNano('1'),
    validator: toNano('1'),
    workers: toNano('1'),
  };
  success(await send(admin, policy(treasury.address, fee, false, undefined, high), pricing));
  const balance = async address => (await chain.getContract(address)).balance;
  const before = await balance(controller);
  const request = submission(dot, controller, { handle: 'Dot', revision: 2, route: 1 });
  const quote = (await chain.runGetMethod(pricing, 'get_quote')).stack;
  assert.equal(quote[4].value, toNano('0.05'));
  assert.equal(quote[6].value, 100n);
  const storage = itemStorage(request, quote[5].value, (await read(collection, 'get_item_cells')).readBigNumber());
  const mint = () => send(alice, request, pricing, fee + allowance(dot) + storage);
  const first = await mint();
  success(first);
  const paid = (receipt, address) =>
    receipt.transactions
      .filter(t => t.inMessage?.info.src?.equals(controller) && t.inMessage.info.dest.equals(address))
      .map(t => t.inMessage.info.value.coins);
  assert.deepEqual(paid(first, treasury.address), [toNano('0.95')]);
  const deposit = first.transactions.find(t => op(t) === 0x504f4f4c).inMessage;
  assert(deposit.info.dest.equals(validator));
  assert.equal(deposit.info.value.coins, defaultFunding.workers);
  assert.deepEqual(await pool({ chain, validator }), [0, 3, 255000000, 0]);
  assert.equal((await balance(controller)) - before, defaultFunding.controller);
  const pages = first.transactions.filter(t => op(t) === 0x50414745).map(t => t.inMessage.info.dest);
  assert.equal(pages.length, 2);
  const recipients = [pricing, collection, validator, ...pages];
  for (const [i, address] of recipients.entries()) {
    const amount = [
      defaultFunding.pricing,
      defaultFunding.collection,
      defaultFunding.validator,
      defaultFunding.names,
      defaultFunding.drawings,
    ][i];
    const transfers = first.transactions.filter(
      t =>
        t.inMessage?.info.src?.equals(controller) &&
        t.inMessage.info.dest.equals(address) &&
        t.inMessage.body.bits.length === 0,
    );
    assert.deepEqual(
      transfers.map(t => t.inMessage.info.value.coins),
      [amount],
    );
  }
  const itemAddress = (await read(collection, 'get_nft_address_by_index', arg(hash(dot)))).readAddress();
  assert.equal(await balance(itemAddress), storage);
  const tracked = [controller, ...recipients, treasury.address];
  const balances = await Promise.all(tracked.map(balance));
  const duplicate = await mint();
  assert.equal(rejected(duplicate), fee);
  assert.deepEqual(await Promise.all(tracked.map(balance)), balances);
  const replay = await send(alice, resume(hash(dot)), collection);
  success(replay);
  for (const address of [...recipients, treasury.address]) assert.deepEqual(paid(replay, address), []);
  assert.equal(await escrow(), 0n);
});

test('policy revisions pin the split and term and reject impossible allocations', async () => {
  const { admin, chain, controller, pricing, treasury, queued, send, mint, escrow, read, collection } = await setup();
  const updated = {
    ...defaultFunding,
    years: 25,
    controller: toNano('0.015'),
    names: toNano('0.025'),
    workers: toNano('0.012'),
  };
  assert.throws(() => policy(treasury.address, 1n, false, updated), /exceeds/);
  assert.throws(() => policy(treasury.address, price, false, { ...updated, years: 0 }), /term/);
  const tooLow = await send(admin, policy(treasury.address, 1n, false), pricing);
  assert(tooLow.transactions.some(t => t.description.computePhase.exitCode === 416));
  const first = await queued();
  await first.next();
  const high = {
    ...defaultTargets,
    controller: toNano('1'),
    pricing: toNano('1'),
    validator: toNano('1'),
    workers: toNano('1'),
  };
  success(await send(admin, policy(treasury.address, price, false, updated, high), pricing));
  const txs = [];
  for await (const tx of first) txs.push(tx);
  const payment = txs => txs.find(t => t.inMessage?.info.dest.equals(treasury.address)).inMessage.info.value.coins;
  assert.equal(payment(txs), toNano('0.16'));
  const credit = txs => txs.find(t => op(t) === 0x504f4f4c).inMessage.info.value.coins;
  assert(!txs.some(t => op(t) === 0x504f4f4c));
  const storage = async bytes => {
    const to = (await read(collection, 'get_nft_address_by_index', arg(hash(bytes)))).readAddress();
    return (await chain.getContract(to)).balance;
  };
  const old = await storage(dot);
  const next = Buffer.from('564d4101e2', 'hex');
  const second = await mint(next, 'Dog', 2);
  success(second);
  assert.equal(payment(second.transactions), toNano('0.1215'));
  assert.equal(credit(second.transactions), updated.workers);
  assert.equal((await storage(next)) * 4n, old);
  const [name, drawing] = second.transactions.filter(t => op(t) === 0x50414745).map(t => t.inMessage.info.dest);
  for (const [address, value] of [
    [name, updated.names],
    [drawing, updated.drawings],
  ]) {
    assert(
      second.transactions.some(
        t =>
          t.inMessage?.info.src?.equals(controller) &&
          t.inMessage.info.dest.equals(address) &&
          t.inMessage.info.value.coins === value,
      ),
    );
  }
  assert.equal(await escrow(), 0n);
});

test('a changed quote or pause blocks new requests but cannot redirect existing fees', async () => {
  const { admin, alice, bob, treasury, mint, escrow, status, send, queued, pricing } = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  assert(!(await iter.next()).value.description.aborted);
  assert.equal(await escrow(), price);
  assert(
    (await send(alice, policy(alice.address, 0n, true), pricing)).transactions.some(
      t => t.description.computePhase.exitCode === 413,
    ),
  );
  success(await send(admin, policy(bob.address, price, true), pricing));
  success(await send(admin, setValidatorBody(bob.address)));
  for await (const tx of iter) assert(!tx.description.aborted);
  assert.equal(await status(dot), 2);
  assert.equal(await escrow(), 0n);
  assert((await treasury.getBalance()) > before);
  for (const rev of [1, 3])
    assert((await mint(dot, 'Cat', rev)).transactions.some(t => t.description.computePhase.exitCode === 416));
});

test('Pricing cannot release escrow twice, exceed the cap, or replace the pinned issuer', async () => {
  const { chain, admin, alice, bob, pricing, controller, treasury, queued, run, next, retire, escrow, send } =
    await generations();
  const stream = await queued();
  await stopAfter(stream, 0x444f4e49);
  const instruction = (payer, amount, grant) =>
    beginCell()
      .storeUint(0x53504c54, 32)
      .storeUint(1, 64)
      .storeAddress(payer)
      .storeRef(
        beginCell()
          .storeCoins(amount)
          .storeCoins(grant)
          .storeCoins(0)
          .storeCoins(0)
          .storeCoins(0)
          .storeCoins(0)
          .storeCoins(0)
          .storeCoins(0),
      )
      .endCell();
  const check = async (from, payer, amount, grant, exit) => {
    const receipt = await chain.sendMessage(
      internal({
        from,
        to: controller,
        value: actionAllowance,
        body: instruction(payer, toNano(amount), toNano(grant)),
      }),
    );
    assert.equal(receipt.transactions[0].description.computePhase.exitCode, exit);
    assert.equal(await escrow(), price);
  };
  await check(bob.address, alice.address, '0.20', '0', 413);
  await check(pricing, bob.address, '0.20', '0', 413);
  await check(pricing, alice.address, '0.19', '0', 412);
  await check(pricing, alice.address, '0.14', '0.06', 412);
  success(await run('set-pricing', controller, next.pricing));
  await check(next.pricing, alice.address, '0.20', '0', 413);
  success(await send(admin, policy(bob.address, toNano('1'), true), pricing));
  success(await retire('pricing'));
  const paid = await finishStream(stream);
  assert.equal(
    paid.transactions.filter(
      t => t.inMessage.info.dest.equals(treasury.address) && t.inMessage.info.value.coins === toNano('0.16'),
    ).length,
    1,
  );
  assert.equal(await escrow(), 0n);
  assert((await chain.getContract(pricing)).balance <= toNano('0.02'));
  const before = await treasury.getBalance();
  const reply = paid.transactions.find(t => op(t) === 0x53504c54).inMessage.body;
  success(await chain.sendMessage(internal({ from: pricing, to: controller, body: reply, value: actionAllowance })));
  assert.equal(await treasury.getBalance(), before);
});

test('registration replay keeps original page readings and returns delayed change to the artist', async () => {
  const { collection, controller, treasury, alice, admin, send, escrow, queued, read, chain } = await setup();
  const it = await queued();
  await stopAfter(it, 0x50414744, 2);
  const address = async (key, byName) => {
    const data = await read(collection, 'get_registry', arg(key), arg(byName ? -1n : 0n), arg(10n));
    data.readBigNumber();
    assert(data.readBoolean());
    return data.readAddress();
  };
  const key = BigInt('0x' + beginCell().storeStringTail('dot').endCell().hash().toString('hex'));
  const pages = [await address(hash(dot), false), await address(key, true)];
  // Later donations must not change the recorded first-write grant on replay.
  for (const to of pages) success(await admin.send({ to, value: toNano('1') }));
  const result = await send(alice, resume(hash(dot)), collection, actionAllowance);
  success(result);
  for (const page of pages)
    assert.equal(
      result.transactions.filter(
        t =>
          t.inMessage.info.src?.equals(controller) &&
          t.inMessage.info.dest.equals(page) &&
          t.inMessage.info.value.coins === defaultFunding.names,
      ).length,
      1,
    );
  const before = await alice.getBalance(),
    retained = (await chain.getContract(controller)).balance;
  const late = await finishStream(it);
  assert(!late.transactions.some(t => t.inMessage.info.dest.equals(treasury.address)));
  assert((await alice.getBalance()) > before);
  assert.equal((await chain.getContract(controller)).balance, retained);
  assert.equal(await escrow(), 0n);
});

test('only the collection can settle; no timeout refund once issuance is submitted', async () => {
  const { chain, alice, escrow, status, send, queued } = await setup();
  const iter = await queued();
  let tx;
  do {
    tx = (await iter.next()).value;
  } while (op(tx) !== 0x44454349);
  const forged = beginCell()
    .storeUint(0x444f4e49, 32)
    .storeUint(1, 64)
    .storeUint(hash(dot), 256)
    .storeMaybeRef(beginCell().storeAddress(alice.address).storeAddress(alice.address))
    .endCell();
  chain.now += 3601;
  for (const body of [forged, reclaimBody(1)]) {
    assert((await send(alice, body)).transactions.some(t => t.description.computePhase.exitCode === 413));
    assert.equal(await escrow(), price);
  }
  for await (const t of iter) assert(!t.description.aborted);
  assert.equal(await status(dot), 2);
  assert.equal(await escrow(), 0n);
});

test('expired validation is refundable, late verdict cannot resurrect it', async () => {
  const { chain, alice, escrow, status, send, queued } = await setup();
  const iter = await queued();
  await iter.next();
  chain.now += 3601;
  assert.equal(rejected(await send(alice, reclaimBody(1))), price);
  for await (const tx of iter) assert(!tx.description.aborted);
  assert.equal(await status(dot), 0);
  assert.equal(await escrow(), 0n);
});

const rows = Buffer.concat([dot, Buffer.alloc(1023, 16)]);
const capacity = async ({ chain, validator }) =>
  (await chain.runGetMethod(validator, 'get_capacity')).stack.map(x => Number(x.value));

async function holdScan(fixture, bytes = rows) {
  const stream = await fixture.queued(bytes);
  for (;;) {
    const tx = (await stream.next()).value;
    assert(tx && !tx.description.aborted);
    if (op({ inMessage: tx.outMessages.get(0) }) === 0x5343414e) return stream;
  }
}

test('permissionless expiry refunds the payer, never the caller; delayed allowance returns once', async () => {
  const f = await setup();
  const { alice, bob, chain, escrow, send, status, validator, treasury } = f;
  const balance = async () => (await chain.getContract(validator)).balance;
  const initial = await balance();
  const stream = await holdScan(f);
  assert.equal(await balance(), initial + toNano('0.02'));
  const [active, , reserved, , id, deadline] = await capacity(f);
  assert.equal(active, 1);
  assert(reserved > 0);
  assert.equal(deadline, chain.now + 3600);
  const plan = await makePlan(['plan-expire-scan', validator.toRawString(), String(id)]);
  const [message] = plan.transaction.messages;
  const body = Cell.fromBase64(message.payload);
  assert(body.equals(expireScan(id)));
  assert(Address.parse(message.address).equals(validator));
  chain.now = deadline - 1;
  const clean = () => send(bob, body, validator, BigInt(message.amount));
  assert((await clean()).transactions.some(t => t.description.computePhase.exitCode === 417));
  chain.now = deadline;
  assert(
    (await send(bob, body, validator, toNano('0.01'))).transactions.some(
      t => t.description.computePhase.exitCode === 412,
    ),
  );
  assert.equal(await escrow(), price);
  const bobBefore = await bob.getBalance();
  const receipt = await clean();
  success(receipt);
  assert.equal(rejected(receipt), price);
  assert(receipt.transactions.find(t => op(t) === 0x52454a32).inMessage.info.dest.equals(alice.address));
  assert((await bob.getBalance()) <= bobBefore);
  assert.equal(await escrow(), 0n);
  assert.equal((await capacity(f))[0], 0);
  assert.equal((await capacity(f))[2], 0);
  assert((await clean()).transactions.some(t => t.description.computePhase.exitCode === 417));
  const delayed = [];
  for await (const tx of stream) delayed.push(tx);
  success({ transactions: delayed });
  assert(delayed.some(t => t.inMessage?.info.dest.equals(alice.address) && t.inMessage.info.value.coins > 0n));
  assert(
    !delayed.some(t => [0x52454a32, 0x44454349].includes(op(t)) || t.inMessage?.info.dest.equals(treasury.address)),
  );
  assert.equal(await status(rows), 0);
});

test('explicit expiry can cover a depleted reserve without taking another job’s allowance', async () => {
  const f = await setup();
  const { chain, validator, escrow, send, bob } = f;
  const first = await holdScan(f);
  const second = await holdScan(f);
  const [, , , , id, expires] = await capacity(f);
  chain.now = expires;
  // Simulate long-unpaid storage leaving only one of the two allowances.
  const account = await chain.getContract(validator);
  const state = account.account;
  state.account.storage.balance.coins = toNano('0.02');
  state.account.storageStats.lastPaid = chain.now;
  account.account = state;
  const before = await bob.getBalance();
  const receipt = await send(bob, expireScan(id), validator, actionAllowance);
  success(receipt);
  assert.equal(rejected(receipt), price);
  assert.equal(account.balance, toNano('0.02'));
  assert(before - (await bob.getBalance()) >= toNano('0.02'));
  assert.equal(await escrow(), price);
  for (const stream of [first, second]) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
  assert.equal((await capacity(f))[0], 0);
});

test('one automatic expiry per new check does not shift deadlines or debit the next payer', async () => {
  const f = await setup();
  const { chain, escrow, validator, mint, send, alice, bob, pricing, controller } = f;
  const start = (await chain.getContract(validator)).balance;
  const stream = await holdScan(f);
  const deadline = chain.now + 3600;
  chain.now += 10;
  const second = await holdScan(f);
  // A checkpoint update must not refresh the original deadline or reorder jobs.
  const intermediate = (await stream.next()).value;
  assert.equal(op(intermediate), 0x5343414e);
  assert.equal((await capacity(f))[5], deadline);
  const replay = await chain.sendMessage(
    internal({ from: validator, to: validator, value: toNano('0.1'), body: intermediate.inMessage.body }),
  );
  assert.equal(replay.transactions[0].description.computePhase.exitCode, 417);
  assert.equal((await capacity(f))[0], 2);
  assert.equal(await escrow(), 2n * price);
  const before = (await chain.getContract(validator)).balance;
  assert(before >= start + toNano('0.04'));
  chain.now = deadline;
  const request = submission(dot, controller, { handle: 'New', revision: 1, route: 1 });
  const result = await send(bob, request, pricing, price + allowance(dot));
  success(result);
  assert.equal(rejected(result), price);
  assert(result.transactions.find(t => op(t) === 0x52454a32).inMessage.info.dest.equals(alice.address));
  assert.equal(await escrow(), price);
  const [jobs, , , , oldest, expiry] = await capacity(f);
  assert.equal(jobs, 1);
  assert.equal(oldest, 2);
  assert.equal(expiry, deadline + 10);
  assert.equal(await f.status(dot), 2);
  // Payer reclamation and a later sweep are independent, not two refunds.
  chain.now = expiry;
  assert.equal(rejected(await send(alice, reclaimBody(2))), price);
  const third = await mint(Buffer.from('564d4101e2', 'hex'), 'Third');
  success(third);
  assert.equal(rejected(third), undefined);
  assert.equal(await escrow(), 0n);
  for (const it of [stream, second]) for await (const tx of it) assert(!tx.description.aborted);
  assert.equal((await capacity(f))[0], 0);
});

const worker = async (f, slot) => (await f.read(f.validator, 'get_worker', arg(BigInt(slot)))).readAddress();
const pool = async f =>
  (await f.chain.runGetMethod(f.validator, 'get_pool')).stack.slice(0, 4).map(x => Number(x.value));
const local = (f, validator) => capacity({ chain: f.chain, validator });

function indexedFan(x) {
  // 8187 non-axis directions (13/4/15 bits), then five dots.
  const vectors = Buffer.alloc(8187 * 4);
  for (let y = 0; y < 8187; y++) {
    vectors.writeUInt32BE(((y << 19) | ((8 + (y % 8)) << 15) | (2 * (8193 + y) - 1)) >>> 0, y * 4);
  }
  const first = x === 0 ? [255, 246, 127, 0] : x <= 2 ? [224 + 12 * x] : [192 + 2 * x, 0];
  return Buffer.concat([
    Buffer.from('564d4101fea2ff0700690f', 'hex'),
    vectors,
    Buffer.of(...first, 224, 224, 224, 224),
  ]);
}

async function generations() {
  const f = await setup();
  const { chain, admin, bob, collection, deploy, send } = f;
  const validator = await deploy(checker, validatorData(43, admin.address));
  const pricing = await deploy(pricer, pricingData(admin.address, bob.address, toNano('0.3')));
  const controller = await deploy(service, controllerData(collection, admin.address, validator, pricing));
  const read = async (address, method) =>
    (await chain.runGetMethod(Address.parse(address), method)).stack.map(x => (x.type === 'int' ? x.value : x.cell));
  async function plan(cmd, ...args) {
    const getState = async address => ({
      state: 'active',
      code: (await chain.getContract(address)).accountState.state.code.toBoc().toString('base64'),
    });
    const { transaction } = await makePlan(['plan-' + cmd, ...args.map(a => String(a))], { read, getState });
    const [msg] = transaction.messages;
    return Cell.fromBase64(msg.payload);
  }
  async function run(cmd, ...args) {
    return send(admin, await plan(cmd, ...args), args[0], actionAllowance);
  }
  const next = { controller, validator, pricing };
  const drain = (to, route = 1, paused = 1) => run('drain', to, route, paused);
  const rotate = (from, to) => run('handover', collection, from, to);
  const retire = role => run('retire', f[role], next[role]);
  const balance = async a => (await chain.getContract(a)).balance;
  return { ...f, next, plan, run, drain, rotate, retire, balance };
}

async function finishStream(stream) {
  const transactions = [];
  for await (const tx of stream) transactions.push(tx);
  const receipt = { transactions };
  success(receipt);
  return receipt;
}

test('draining bars delayed quotes, preserves escrow through cutover and allows rollback', async () => {
  const f = await generations();
  const {
    next,
    alice,
    bob,
    chain,
    controller,
    collection,
    send,
    read,
    escrow,
    status,
    queued,
    plan,
    drain,
    rotate,
    retire,
  } = f;
  await assert.rejects(rotate(controller, next.controller), /Drain the current/);
  const late = await queued();
  const old = await holdScan(f);
  assert.equal(await escrow(), price);
  const unauthorized = await send(bob, await plan('drain', controller, 1, 1));
  assert(unauthorized.transactions.some(tx => tx.description.computePhase.exitCode === 413));
  success(await drain(controller));
  const stale = [];
  for await (const tx of late) stale.push(tx);
  assert(stale.some(tx => tx.description.computePhase.exitCode === 416));
  assert(stale.some(t => t.inMessage.info.dest.equals(alice.address) && t.inMessage.info.value.coins > price));
  assert.equal(await escrow(), price);
  await assert.rejects(retire('controller'), /not the active/);
  const switchBody = await plan('handover', collection, controller, next.controller);
  success(await rotate(controller, next.controller));
  assert((await retire('controller')).transactions.some(t => t.description.computePhase.exitCode === 412));
  const mint = submission(dot, next.controller, { handle: 'New', revision: 1, route: 1 });
  const fresh = await send(alice, mint, next.pricing, toNano('1'));
  success(fresh);
  assert.equal(await status(dot), 2);
  assert.equal(
    fresh.transactions.filter(
      t => t.inMessage?.info.dest.equals(bob.address) && t.inMessage.info.value.coins === toNano('0.26'),
    ).length,
    1,
  );
  const settled = await finishStream(old);
  assert.equal(
    settled.transactions.filter(
      t => t.inMessage?.info.dest.equals(f.treasury.address) && t.inMessage.info.value.coins === toNano('0.16'),
    ).length,
    1,
  );
  assert.equal(await escrow(), 0n);
  assert.equal(await status(rows), 2);
  assert.equal((await chain.runGetMethod(collection, 'get_handover')).stack[1].value, 0n);
  success(await drain(next.controller));
  success(await drain(controller, 2, 0));
  success(await rotate(next.controller, controller));
  const replay = await send(f.admin, switchBody, collection);
  assert(replay.transactions.some(tx => tx.description.computePhase.exitCode === 416));
  assert((await read(collection, 'get_mint_controller')).readAddress().equals(controller));
  const newer = Buffer.from('564d4101e2', 'hex');
  success(await f.mint(newer, 'Back', 1, 3));
  assert.equal(await status(newer), 2);
});

test('handover includes submitted issues and emergency revocation refunds before admission', async () => {
  for (const mode of ['complete', 'revoke', 'expire']) {
    const f = await generations();
    const { admin, collection, controller, next, chain, escrow, drain, rotate, send } = f;
    const it = await f.queued();
    for (;;) {
      const tx = (await it.next()).value;
      assert(tx && !tx.description.aborted);
      if (op({ inMessage: tx.outMessages.get(0) }) === 0x49534654) break;
    }
    success(await drain(controller));
    success(await rotate(controller, next.controller));
    if (mode === 'complete') {
      await finishStream(it);
      assert.equal(await f.status(dot), 2);
    } else {
      if (mode === 'revoke') success(await send(admin, authorize(next.controller), collection));
      else chain.now += 3600;
      const transactions = [];
      for await (const tx of it) transactions.push(tx);
      assert.equal(rejected({ transactions }), price);
      assert.equal(await f.status(dot), 0);
    }
    assert.equal(await escrow(), 0n);
  }
});

test('retirement waits for workers, migrates only surplus and locks each destination', async t => {
  const f = await generations();
  const {
    chain,
    admin,
    alice,
    bob,
    next,
    controller,
    pricing,
    validator,
    escrow,
    send,
    plan,
    retire,
    drain,
    rotate,
    balance,
  } = f;
  const workers = await Promise.all([1, 2, 3].map(i => worker(f, i)));
  const held = [];
  for (let i = 1; i <= 12; i++) held.push(await holdScan(f, indexedFan(i)));
  assert.equal((await pool(f))[3], 7);
  success(await drain(controller));
  success(await rotate(controller, next.controller));
  success(await send(admin, policy(f.treasury.address, price, true), pricing));
  assert((await retire('validator')).transactions.some(tx => tx.description.computePhase.exitCode === 412));
  chain.now += 3600;
  for (const stream of held.slice(0, 3)) assert.equal(rejected(await finishStream(stream)), price);
  const blocked = await retire('validator');
  assert.equal(blocked.transactions.filter(t => t.description.computePhase.exitCode === 412).length, 3);
  assert.equal((await pool(f))[3], 7);
  assert.equal(await escrow(), 9n * price);
  for (const stream of held.slice(3)) assert.equal(rejected(await finishStream(stream)), price);
  assert.equal(await escrow(), 0n);
  const roles = ['validator', 'controller', 'pricing'];
  for (const role of roles) {
    const body = await plan('retire', f[role], next[role]);
    const refused = await send(bob, body, f[role]);
    assert(refused.transactions.some(tx => tx.description.computePhase.exitCode === 413));
    const prior = await balance(next[role]);
    success(await retire(role));
    const delta = (await balance(next[role])) - prior;
    t.diagnostic(role + ' successor credit including final attachment: ' + delta);
    assert(delta > actionAllowance);
    const keep = role === 'validator' ? toNano('0.04') : toNano('0.02');
    assert.equal(await balance(f[role]), keep);
    assert((await f.read(f[role], 'get_successor')).readAddress().equals(next[role]));
    assert((await retire(role)).transactions.some(tx => tx.description.computePhase.exitCode === 412));
    assert.equal(await balance(next[role]), prior + delta);
  }
  // An old contribution can arrive after the initial transfer. It is
  // recoverable only to the same pinned replacement.
  await assert.rejects(plan('set-validator', next.controller, validator), /active primary/);
  const credit = await balance(next.pricing);
  success(await alice.send({ to: pricing, value: toNano('0.01') }));
  success(await retire('pricing'));
  assert((await balance(next.pricing)) > credit + actionAllowance);
  assert.equal(await balance(pricing), toNano('0.02'));
  for (const address of workers) assert.equal(await balance(address), toNano('0.005'));
  assert.equal((await pool(f))[3], 0);
  assert((await drain(controller, 2, 0)).transactions.some(tx => tx.description.computePhase.exitCode === 416));
  await assert.rejects(plan('retire', pricing, next.validator), /Incompatible/);
  const redirect = await send(
    admin,
    beginCell().storeUint(0x52455452, 32).storeAddress(alice.address).endCell(),
    pricing,
  );
  assert(redirect.transactions.some(tx => tx.description.computePhase.exitCode === 416));
  const mint = submission(dot, next.controller, { handle: 'New', revision: 1, route: 1 });
  success(await send(alice, mint, next.pricing, toNano('1')));
  assert.equal(await f.status(dot), 2);
});

test('an idle generation can retire without deploying dormant workers', async t => {
  const f = await generations();
  const { admin, controller, pricing, next, retire, balance } = f;
  const roles = ['controller', 'pricing', 'validator'];
  const total = async generation => {
    const funds = await Promise.all(roles.map(role => balance(generation[role])));
    return funds.reduce((a, b) => a + b, 0n);
  };
  const start = await total(f);
  const wallet = await admin.getBalance();
  success(await f.drain(controller));
  success(await f.rotate(controller, next.controller));
  success(await f.send(admin, policy(f.treasury.address, price, true), pricing, actionAllowance));
  const before = await admin.getBalance();
  const prior = await total(next);
  for (const role of roles) success(await retire(role));
  const net = (await total(next)) - prior - (before - (await admin.getBalance()));
  assert.equal(await total(f), toNano('0.08'));
  for (let i = 1; i <= 3; i++) assert.equal(await balance(await worker(f, i)), 0n);
  assert(net > toNano('0.61') && net < start - toNano('0.08'));
  t.diagnostic('Idle: ' + start + ' initial, ' + net + ' net recovered, ' + (wallet - before) + ' cutover nanounits');
});

test('primary and all three workers finish under pinned terms across a full service replacement', async t => {
  const f = await generations();
  const {
    next,
    chain,
    admin,
    alice,
    controller,
    collection,
    pricing,
    send,
    read,
    escrow,
    drain,
    rotate,
    retire,
    balance,
  } = f;
  const roles = ['controller', 'pricing', 'validator'];
  const workers = await Promise.all([1, 2, 3].map(i => worker(f, i)));
  const total = async accounts => (await Promise.all(accounts.map(balance))).reduce((a, b) => a + b, 0n);
  const old = [...roles.map(role => f[role]), ...workers];
  const replacements = roles.map(role => next[role]);
  const start = await total(old);
  const held = [];
  for (let i = 0; i < 32; i++) held.push(await holdScan(f));
  const jobs = [{ stream: held.pop(), bytes: rows }];
  for (let i = 1; i <= 3; i++) {
    const bytes = Buffer.concat([rows, Buffer.alloc(i, 16)]);
    const stream = await chain.sendMessageIter(
      internal({
        from: alice.address,
        to: pricing,
        value: toNano('1'),
        body: submission(bytes, controller, { handle: 'Worker' + i, revision: 1, route: 1 }),
      }),
      { allowParallel: true },
    );
    for (;;) {
      const tx = (await stream.next()).value;
      assert(tx && !tx.description.aborted);
      if (op({ inMessage: tx.outMessages.get(0) }) === 0x5343414e) {
        assert(tx.inMessage.info.dest.equals(workers[i - 1]));
        break;
      }
    }
    jobs.push({ stream, bytes });
  }
  const wallet = await admin.getBalance();
  success(await drain(controller));
  success(await rotate(controller, next.controller));
  success(await send(admin, policy(f.bob.address, toNano('0.4'), true), pricing, actionAllowance));
  const mint = submission(dot, next.controller, { handle: 'New', revision: 1, route: 1 });
  success(await send(alice, mint, next.pricing, toNano('1')));
  for (const { stream, bytes } of jobs) {
    const receipt = await finishStream(stream);
    assert.equal(
      receipt.transactions.filter(
        tx => tx.inMessage?.info.dest.equals(f.treasury.address) && tx.inMessage.info.value.coins === toNano('0.16'),
      ).length,
      1,
    );
    const address = (await read(collection, 'get_nft_address_by_index', arg(hash(bytes)))).readAddress();
    const data = await read(address, 'get_drawing_bytes', arg(0n), arg(BigInt(bytes.length)));
    assert.deepEqual(Buffer.from(readDrawing(data.readCell(), bytes.length)), bytes);
  }
  chain.now += 3600;
  for (const stream of held) assert.equal(rejected(await finishStream(stream)), price);
  assert.equal(await escrow(), 0n);
  const available = await total(old);
  const prior = await total(replacements);
  const before = await admin.getBalance();
  for (const role of roles) success(await retire(role));
  const credit = (await total(replacements)) - prior;
  const debit = before - (await admin.getBalance());
  const retained = await total(old);
  const net = credit - debit;
  assert.equal(retained, toNano('0.095'));
  // No fixed retained percentage of these sales: all three services met
  // their balance targets. Bound the actual migration cost, not revenue.
  assert(net > available - retained - toNano('0.01') && net < available - retained);
  t.diagnostic(
    'nanounits: ' +
      JSON.stringify(
        {
          start,
          available,
          retained,
          credit,
          debit,
          net,
          migrationCost: available - retained - net,
          cutoverCost: wallet - before,
        },
        (_, v) => (typeof v === 'bigint' ? String(v) : v),
      ),
  );
  assert.equal((await pool({ ...f, validator: next.validator }))[3], 0);
  assert.equal(await f.status(dot), 2);
});

test('rotating just the Validator keeps earlier checks on their original service', async () => {
  const f = await generations();
  const drawing = rows.subarray(0, 1004); // 1,000 dots
  const stream = await holdScan(f, drawing);
  // Inspect the actual job, not a simulated split of the input.
  const state = (await f.chain.getContract(f.validator)).accountState.state.data.beginParse().skip(32 + 64 + 8 + 16);
  const jobs = state.loadDict(Dictionary.Keys.BigUint(64), Dictionary.Values.Cell());
  const bundle = jobs
    .values()[0]
    .refs[1].beginParse()
    .skip(32 + 16 + 16);
  bundle.loadRef(); // content
  bundle.loadMaybeRef(); // leaves
  const partial = bundle.loadMaybeRef();
  assert(partial && !partial.refs.length);
  const pending = (partial.bits.length - 256) / 124;
  assert(Number.isInteger(pending) && pending > 0 && pending < 6, `pending records: ${pending}`);
  success(await f.run('set-validator', f.controller, f.next.validator));
  const newer = await f.mint(dot, 'New', 1, 2);
  success(newer);
  assert(newer.transactions.some(t => op(t) === 0x43484b21 && t.inMessage.info.dest.equals(f.next.validator)));
  const old = await finishStream(stream);
  assert(old.transactions.some(t => op(t) === 0x44454349 && t.inMessage.info.src.equals(f.validator)));
  assert.equal(await f.status(drawing), 2);
  // Another payer, name and TON tree still reach the same registry key.
  // The replacement Validator must accept the proof; only registration
  // can reject this duplicate. Preserve even the original physical bytes.
  const id = hash(drawing);
  const address = async () => (await f.read(f.collection, 'get_nft_address_by_index', arg(id))).readAddress();
  const item = await address();
  const data = async () => (await f.chain.getContract(item)).accountState.state.data;
  const before = await data();
  const alternate = contentTree(drawing, 127);
  assert(!before.refs[1].equals(alternate));
  const draft = beginCell()
    .storeRef(beginCell().storeStringTail('Duplicate'))
    .storeRef(beginCell().storeUint(id, 256).storeRef(alternate))
    .endCell();
  const duplicate = await f.send(f.bob, acceptQuote(f.controller, 2, 1, draft), f.pricing, price + allowance(drawing));
  assert.equal(rejected(duplicate), price);
  const refusal = duplicate.transactions.find(t => op(t) === 0x52454a32);
  assert.equal(refusal.inMessage.body.beginParse().skip(32).loadUint(32), 415);
  assert((await address()).equals(item));
  assert((await data()).equals(before));
  assert.equal(await f.status(dot), 2);
  assert.equal(await f.escrow(), 0n);
});

test('only proven right-hand tails release the vector positions reservation', async () => {
  for (const x of [0, 1]) {
    const f = await setup();
    const { chain, escrow, validator, status } = f;
    const bytes = indexedFan(x);
    const cells = async () => (await chain.getContract(validator)).account.account.storageStats.used.cells;
    const initial = await cells();
    const stream = await holdScan(f, bytes);
    // Framing can checkpoint before admission to the geometry scan.
    for (let i = 0; i < 5 && (await capacity(f))[2] < 10000; i++) {
      assert(!(await stream.next()).value.description.aborted);
    }
    const [active, , reserved, limit, , expires] = await capacity(f);
    assert.equal(active, 1);
    assert(x === 0 ? reserved > limit / 2 : reserved > 16000 && reserved < limit / 3);
    assert((await cells()) - initial < 1000n);
    chain.now = expires;
    const pending = [];
    for await (const tx of stream) pending.push(tx);
    success({ transactions: pending });
    assert.equal(rejected({ transactions: pending }), price);
    assert.equal(await status(bytes), 0);
    assert.equal(await cells(), initial);
    assert.equal((await capacity(f))[2], 0);
    assert.equal(await escrow(), 0n);
  }
});

test('indexed overflow uses three workers, retries only once, and protects the primary balance', async () => {
  const f = await setup();
  const { chain, validator, escrow, mint, status } = f;
  const workers = await Promise.all([1, 2, 3].map(i => worker(f, i)));
  const accounts = [validator, ...workers];
  assert.equal(new Set(accounts.map(a => a.toRawString())).size, 4);
  assert.deepEqual(await pool(f), [0, 3, 250000000, 0]);
  const held = [];
  for (let i = 1; i <= 12; i++) held.push(await holdScan(f, indexedFan(i)));
  for (const address of accounts) {
    const [jobs, , reserved, limit] = await local(f, address);
    assert.equal(jobs, 3);
    assert(reserved > limit * 0.8 && reserved <= limit);
  }
  assert.deepEqual(await pool(f), [0, 3, 190000000, 7]);
  const budget = await capacity(f);
  const bytes = indexedFan(13);
  const refused = await mint(bytes, 'Extra');
  success(refused);
  assert.equal(rejected(refused), price);
  assert.equal(
    refused.transactions
      .find(t => op(t) === 0x52454a32)
      .inMessage.body.beginParse()
      .skip(32)
      .loadUint(32),
    429,
  );
  const attempts = refused.transactions.filter(t => op(t) === 0x5844454c);
  assert.equal(attempts.length, 2);
  assert(!attempts[0].inMessage.info.dest.equals(attempts[1].inMessage.info.dest));
  assert.equal(refused.transactions.filter(t => op(t) === 0x4e455854).length, 1);
  assert.equal(await status(bytes), 0);
  assert.equal(await escrow(), 12n * price);
  assert.deepEqual(await capacity(f), budget);
  success(await mint(dot, 'Small'));
  assert.equal(await status(dot), 2);
  assert.deepEqual(await capacity(f), budget);
  chain.now = budget[5];
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
  for (const address of accounts) assert.deepEqual(await local(f, address), [0, 32, 0, 60000, 0, 0]);
  assert((await chain.getContract(validator)).balance > toNano('0.09'));
});

test('worker rent accumulates on the primary and replenishes only activated slots', async () => {
  const f = await setup();
  const { chain, validator, mint, escrow } = f;
  const [first, unused] = await Promise.all([worker(f, 1), worker(f, 2)]);
  const balance = async a => (await chain.getContract(a)).balance;
  const held = [];
  for (let i = 0; i < 32; i++) held.push(await holdScan(f));
  assert.equal(await balance(first), 0n);
  const delegated = await mint();
  success(delegated);
  assert.equal(delegated.transactions.filter(t => op(t) === 0x5844454c).length, 1);
  assert.deepEqual(await pool(f), [0, 3, 230000000, 1]);
  assert.equal(await balance(first), toNano('0.02'));
  assert.equal(await balance(unused), 0n);
  chain.now += 3600;
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
  const year = 365 * 86400;
  chain.now += year - 3600;
  const topup = await mint(Buffer.from('564d4101e2', 'hex'), 'Year');
  success(topup);
  const payments = receipt =>
    receipt.transactions.filter(t => t.inMessage?.info.src?.equals(validator) && t.inMessage.info.dest.equals(first));
  assert.equal(payments(topup).length, 1);
  const transfer = payments(topup)[0];
  const rent = transfer.description.storagePhase.storageFeesCollected;
  assert(rent > 0n && transfer.inMessage.info.value.coins > rent);
  assert((await balance(first)) >= toNano('0.02'));
  assert.equal(await balance(unused), 0n);
  const [, , reserve, mask] = await pool(f);
  assert(reserve > 0 && reserve < 230000000);
  assert.equal(mask, 1);
  const again = await mint(Buffer.from('564d4101e4', 'hex'), 'SameYear');
  success(again);
  assert.equal(payments(again).length, 0);
  assert.equal((await pool(f))[2], reserve);
});

test('a bounced first dispatch restores its seed and refunds without rerouting', async () => {
  const f = await setup();
  const { chain, escrow, mint, validator } = f;
  const held = [];
  for (let i = 1; i <= 3; i++) held.push(await holdScan(f, indexedFan(i)));
  const address = await worker(f, 1);
  // A non-worker at the destination rejects the internal Delegate.
  await chain.setShardAccount(
    address,
    createShardAccount({ address, code: checker, data: validatorData(1, f.admin.address), balance: toNano('0.35') }),
  );
  const before = (await chain.getContract(validator)).balance;
  const failed = await mint(indexedFan(4), 'Blocked');
  assert.equal(failed.transactions.filter(t => op(t) === 0x5844454c).length, 1);
  assert.equal(rejected(failed), price);
  assert.deepEqual(await pool(f), [0, 3, 250000000, 0]);
  assert.equal((await chain.getContract(validator)).balance, before);
  assert.equal(await escrow(), 3n * price);
  chain.now += 3600;
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
});

test('a delayed handoff retains its deadline even when a newer job arrives first', async () => {
  const f = await setup();
  const { chain, queued, validator, escrow } = f;
  const held = [];
  for (let i = 1; i <= 3; i++) held.push(await holdScan(f, indexedFan(i)));
  const address = await worker(f, 1);
  const deadline = chain.now + 3600;
  const delayed = await queued(indexedFan(4));
  let out;
  do {
    const tx = (await delayed.next()).value;
    assert(tx && !tx.description.aborted);
    out = tx.outMessages.get(0);
  } while (op({ inMessage: out }) !== 0x5844454c);
  assert(out.info.src.equals(validator) && out.info.dest.equals(address));
  chain.now += 10;
  for (let i = 5; i <= 7; i++) held.push(await holdScan(f, indexedFan(i)));
  assert.deepEqual((await local(f, address)).slice(4), [1, deadline + 10]);
  assert(!(await delayed.next()).value.description.aborted);
  assert.deepEqual((await local(f, address)).slice(4), [2, deadline]);
  chain.now = deadline;
  const expired = [];
  for await (const tx of delayed) expired.push(tx);
  success({ transactions: expired });
  assert.equal(rejected({ transactions: expired }), price);
  assert.deepEqual((await local(f, address)).slice(4), [1, deadline + 10]);
  chain.now += 10;
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
});

test('a busy worker reroutes internally; only authenticated reports can settle or expire', async () => {
  const f = await setup();
  const { chain, validator, escrow, mint, status, send, bob, treasury } = f;
  const workers = await Promise.all([1, 2, 3].map(i => worker(f, i)));
  const [, limit] = await capacity(f);
  assert.equal(limit, 32);
  const held = [];
  for (let i = 0; i < 4 * limit; i++) held.push(await holdScan(f));
  for (const address of [validator, ...workers]) assert.equal((await local(f, address))[0], limit);
  assert.equal(await escrow(), 128n * price);
  const refused = await mint();
  success(refused);
  assert.equal(rejected(refused), price);
  assert.equal(await status(dot), 0);
  // Only worker 1 has a free slot. The previous refusal went to 1 then
  // 2, so the primary will select 3 first, then retry on 1.
  const [freed] = held.splice(limit, 1);
  for await (const tx of freed) assert(!tx.description.aborted);
  assert.equal(await status(rows), 2);
  const routed = await mint(dot, 'Next');
  success(routed);
  const attempts = routed.transactions.filter(t => op(t) === 0x5844454c);
  assert.equal(attempts.length, 2);
  assert(attempts[0].inMessage.info.dest.equals(workers[2]));
  assert(attempts[1].inMessage.info.dest.equals(workers[0]));
  assert.equal(routed.transactions.filter(t => t.inMessage?.info.dest.equals(treasury.address)).length, 1);
  assert.equal(await status(dot), 2);
  const forged = async (type, dest) => {
    const body = routed.transactions.find(t => op(t) === type).inMessage.body;
    assert((await send(bob, body, dest)).transactions.some(t => t.description.computePhase.exitCode === 413));
  };
  await forged(0x5844454c, workers[0]);
  await forged(0x4e455854, validator);
  await forged(0x58444f4e, validator);
  assert.equal(await escrow(), 127n * price);
  const [, , , , job, deadline] = await local(f, workers[0]);
  const sweep = () => send(bob, expireScan(job), workers[0], actionAllowance);
  assert((await sweep()).transactions.some(t => t.description.computePhase.exitCode === 417));
  chain.now = deadline;
  const cleaned = await sweep();
  success(cleaned);
  assert.equal(rejected(cleaned), price);
  assert.equal(await escrow(), 126n * price);
  const retry = await mint(Buffer.from('564d4101e2', 'hex'), 'After');
  success(retry);
  assert.equal(rejected(retry), price); // one old request expired
  assert.equal((await capacity(f))[0], limit - 1);
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(), 0n);
  for (const address of [validator, ...workers]) assert.deepEqual(await local(f, address), [0, limit, 0, 60000, 0, 0]);
});

test('only the validator can advance a checkpoint; expiry refunds once even if scanning finishes', async () => {
  const { chain, alice, validator, escrow, status, send, queued, treasury } = await setup();
  const bytes = Buffer.concat([dot, Buffer.alloc(1023, 16)]);
  const before = await treasury.getBalance();
  const iter = await queued(bytes);
  let tx;
  do {
    tx = (await iter.next()).value;
  } while (op(tx) !== 0x5343414e);
  assert.equal(await escrow(), price);
  const forged = await send(alice, tx.inMessage.body, validator);
  assert(forged.transactions.some(t => t.description.computePhase.exitCode === 413));
  chain.now += 3601;
  assert.equal(rejected(await send(alice, reclaimBody(1))), price);
  assert.equal(await escrow(), 0n);
  const transactions = [];
  for await (const pending of iter) transactions.push(pending);
  success({ transactions });
  assert(transactions.some(t => op(t) === 0x44454349));
  assert.equal(rejected({ transactions }), undefined);
  assert.equal(await status(bytes), 0);
  assert.equal(await treasury.getBalance(), before);
  assert.equal(await escrow(), 0n);
});

test('controller retirement refunds validation not yet registered by the collection', async () => {
  const { collection, admin, alice, escrow, status, send, queued } = await setup();
  const iter = await queued();
  await iter.next();
  await send(admin, authorize(alice.address), collection);
  const transactions = [];
  for await (const tx of iter) transactions.push(tx);
  assert.equal(rejected({ transactions }), price);
  assert.equal(await status(dot), 0);
  assert.equal(await escrow(), 0n);
});

// Pause delivery, not contract state. Replay the original messages *after*
// recovery to exercise both orderings without synthesizing acknowledgements.
async function stopAfter(stream, opcode, occurrence = 1) {
  for (;;) {
    const tx = (await stream.next()).value;
    assert(tx && !tx.description.aborted);
    if (op(tx) === opcode && --occurrence === 0) return;
  }
}

test('one later admission reconciles every interruption and late delivery cannot double settle', async () => {
  for (const [cut, n, installed] of [
    [0x50524943, 1, false],
    [0x43484b21, 1, false],
    [0x44454349, 1, false],
    [0x49534654, 1, false],
    [0x494e5354, 1, true],
    [0x53454144, 1, true],
    [0x50414745, 1, true],
    [0x50414744, 1, true],
    [0x50414745, 2, true],
    [0x50414744, 2, true],
    [0x444f4e49, 1, true],
    [0x46414354, 1, true],
  ]) {
    const f = await setup();
    const { chain, alice, bob, controller, collection, treasury, send, status, escrow, read } = f;
    const stream = await f.queued();
    await stopAfter(stream, cut, n);
    const id = hash(dot);
    const address = (await read(collection, 'get_nft_address_by_index', arg(id))).readAddress();
    const next = Buffer.from('564d4101e2', 'hex');
    const request = submission(next, controller, { handle: 'Later', revision: 1, route: 1 });
    chain.now += 86400;
    assert.equal(await escrow(), price);
    const result = await send(bob, request, f.pricing, toNano('1'));
    success(result);
    assert.equal(await status(next), 2);
    assert.equal(await status(dot), installed ? 2 : 0);
    assert.equal(await escrow(), 0n);
    const late = [];
    for await (const tx of stream) late.push(tx);
    const all = [...result.transactions, ...late];
    const payouts = all.filter(t => t.inMessage?.info.dest.equals(treasury.address));
    assert.deepEqual(
      payouts.map(t => t.inMessage.info.value.coins),
      Array(installed ? 2 : 1).fill(price - toNano('0.04')),
    );
    const refunds = all.filter(t => op(t) === 0x52454a32);
    assert.equal(refunds.length, installed ? 0 : 1);
    if (!installed) {
      assert(refunds[0].inMessage.info.dest.equals(alice.address));
      assert.equal(refunds[0].inMessage.info.value.coins, price);
      const account = await chain.getContract(address);
      assert(!account.accountState?.state?.code?.equals(item));
      assert.equal(await status(dot), 0);
      // Reusing both identities is safe even if a stale Activate bounced.
      success(await f.mint());
    }
    assert.equal(await status(dot), 2);
    assert.equal(await escrow(), 0n);
  }
});

test('an overdue installation cannot replace a new owner after both locks are released', async () => {
  for (const cut of [0x44454349, 0x49534654]) {
    const { chain, queued, controller, collection, pricing, bob, read, escrow, mint, send } = await setup();
    const delayed = await queued();
    await stopAfter(delayed, cut);
    chain.now += 14400;
    const recovery = await mint(Buffer.from('564d4101e2', 'hex'), 'Other');
    assert.equal(rejected(recovery), price);
    assert.equal(await escrow(), 0n);
    success(
      await send(bob, submission(dot, controller, { handle: 'Dot', route: 1, revision: 1 }), pricing, toNano('1')),
    );
    const address = (await read(collection, 'get_nft_address_by_index', arg(hash(dot)))).readAddress();
    const before = (await chain.getContract(address)).balance;
    for await (const tx of delayed) assert.notEqual(op(tx), 0x52454a32);
    const nft = await read(address, 'get_nft_data');
    assert.equal(nft.readNumber(), -1);
    assert.equal(nft.readBigNumber(), hash(dot));
    assert(nft.readAddress().equals(collection));
    assert(nft.readAddress().equals(bob.address));
    assert.equal((await chain.getContract(address)).balance, before);
    assert.equal(await escrow(), 0n);
  }
});

test('lost duplicate refusals use the exact controller and request, not the winning receipt', async () => {
  for (const sameDrawing of [true, false]) {
    const { queued, chain, alice, bob, send, escrow, status, controller, pricing, treasury, mint } = await setup();
    const it = await queued();
    await stopAfter(it, 0x50524943);
    const winner = sameDrawing ? dot : Buffer.from('564d4101e2', 'hex');
    success(
      await send(bob, submission(winner, controller, { handle: 'Dot', revision: 1, route: 1 }), pricing, toNano('1')),
    );
    for (;;) {
      const t = (await it.next()).value;
      assert(t && !t.description.aborted);
      if (op({ inMessage: t.outMessages.get(0) }) === 0x444f4e49) break;
    }
    assert.equal(await escrow(), price);
    chain.now += 14400;
    const result = await mint(Buffer.from('564d4101e4', 'hex'), 'Other');
    success(result);
    const late = await finishStream(it);
    const all = [...result.transactions, ...late.transactions];
    const refunds = all.filter(tx => op(tx) === 0x52454a32);
    assert.equal(refunds.length, 1);
    assert(refunds[0].inMessage.info.dest.equals(alice.address));
    assert.equal(await status(winner), 2);
    assert.equal(all.filter(tx => tx.inMessage?.info.dest.equals(treasury.address)).length, 1);
    assert.equal(await escrow(), 0n);
  }
});

test('primary traffic frees an expired worker checkpoint without funding it from the next payer', async () => {
  const f = await setup();
  const held = [];
  for (let i = 0; i < 32; i++) held.push(await holdScan(f));
  const pending = await holdScan(f, Buffer.concat([rows, Buffer.of(16)]));
  const address = await worker(f, 1);
  assert.equal((await local(f, address))[0], 1);
  for (const it of held) await finishStream(it);
  assert.equal(await f.escrow(), price);
  f.chain.now += 3601;
  const before = (await f.chain.getContract(f.controller)).balance;
  const request = submission(dot, f.controller, { handle: 'Next', revision: 1, route: 1 });
  const result = await f.send(f.bob, request, f.pricing, toNano('1'));
  success(result);
  assert.equal(rejected(result), price);
  assert(result.transactions.find(t => op(t) === 0x52454a32).inMessage.info.dest.equals(f.alice.address));
  assert.equal((await local(f, address))[0], 0);
  assert.equal(await f.escrow(), 0n);
  assert.equal(await f.status(dot), 2);
  const after = (await f.chain.getContract(f.controller)).balance;
  assert(after >= before - price - actionAllowance - toNano('0.001'));
  assert.equal(rejected(await finishStream(pending)), undefined);
});

test('a later settlement can wake the draining Controller without new mint authority', async () => {
  const f = await generations();
  const { next, chain, controller, collection, escrow, status, send, alice } = f;
  // A fully funded Collection gets no optional settlement transfer.
  success(await f.admin.send({ to: collection, value: toNano('1') }));
  const it = await f.queued();
  await stopAfter(it, 0x494e5354);
  const second = await f.queued(Buffer.from('564d4101e2', 'hex'));
  await stopAfter(second, 0x50524943);
  success(await f.drain(controller));
  success(await f.rotate(controller, next.controller));
  chain.now += 86400;
  for (let i = 0; i < 2; i++) {
    const request = submission(Buffer.concat([dot, Buffer.alloc(1 + i, 16)]), next.controller, {
      handle: 'Next' + i,
      revision: 1,
      route: 1,
    });
    const result = await send(alice, request, next.pricing, toNano('1'));
    success(result);
    assert(!result.transactions.some(t => t.inMessage?.info.dest.equals(collection) && !t.inMessage.body.bits.length));
    assert.equal(await escrow(), i === 0 ? price : 0n);
  }
  assert.equal(await status(dot), 2);
  assert((await f.read(collection, 'get_mint_controller')).readAddress().equals(next.controller));
  for (const stream of [it, second]) for await (const tx of stream) assert.notEqual(op(tx), 0x52454a32);
  assert.equal(await escrow(), 0n);
});

test('an interrupted automatic probe can be funded again without a new mint', async () => {
  const f = await setup();
  const { chain, controller, queued, escrow, status } = f;
  const it = await queued();
  await stopAfter(it, 0x494e5354);
  const read = async (address, method, args) =>
    (
      await chain.runGetMethod(
        Address.parse(address),
        method,
        args.map(([, value]) => arg(BigInt(value))),
      )
    ).stack.map(x => (x.type === 'int' ? x.value : x.cell));
  const plan = () => makePlan(['plan-recover', controller.toRawString(), '1'], { read });
  await assert.rejects(plan(), /not due/);
  chain.now += 14400;
  const later = await queued(Buffer.from('564d4101e2', 'hex'));
  await stopAfter(later, 0x52435652);
  const [msg] = (await plan()).transaction.messages;
  const result = await f.send(f.bob, Cell.fromBase64(msg.payload), controller, BigInt(msg.amount));
  success(result);
  assert.equal(await status(dot), 2);
  assert.equal(await escrow(), price);
  for (const stream of [it, later])
    for await (const tx of stream) {
      if (tx.inMessage?.info.dest.equals(f.treasury.address)) assert.fail('double settlement');
    }
  assert.equal(await escrow(), 0n);
});

test('the CLI resume value settles every interrupted installation and page acknowledgement', async () => {
  for (const stop of [0, 1, 2]) {
    const { treasury, collection, alice, queued, status, escrow, send } = await setup();
    const iter = await queued();
    let writes = 0;
    for await (const tx of iter) {
      assert(!tx.description.aborted);
      if (stop === 0 ? op(tx) === 0x494e5354 : op(tx) === 0x50414745 && ++writes === stop) break;
    }
    assert.equal(await status(dot), 1);
    assert.equal(await escrow(), price);
    const replay = await send(alice, resume(hash(dot)), collection, actionAllowance);
    success(replay);
    assert.equal(await status(dot), 2);
    assert.equal(await escrow(), 0n);
    const payments = replay.transactions.filter(t => t.inMessage?.info.dest.equals(treasury.address));
    assert.deepEqual(
      payments.map(t => t.inMessage.info.value.coins),
      [price - toNano('0.04')],
    );
  }
});

test('lost collection notification can be replayed without a second charge or payout', async () => {
  const { collection, treasury, alice, send, escrow, status, queued } = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  // Stop after the collection commits its record but before the controller sees Issued.
  for await (const tx of iter) {
    if (op(tx) === 0x50414744 && (await status(dot)) === 2) break;
  }
  assert.equal(await status(dot), 2);
  assert.equal(await escrow(), price);
  assert.equal(await treasury.getBalance(), before);
  success(await send(alice, resume(hash(dot)), collection, actionAllowance));
  assert.equal(await escrow(), 0n);
  const after = await treasury.getBalance();
  assert(after > before);
  success(await send(alice, resume(hash(dot)), collection));
  assert.equal(await treasury.getBalance(), after);
});

test('an inactive validator bounces and returns the held fee', async () => {
  const { admin, escrow, mint, send, status } = await setup();
  success(await send(admin, setValidatorBody(new Address(0, Buffer.alloc(32, 91)))));
  const receipt = await mint(dot, 'Bounce', 1, 2);
  assert.equal(rejected(receipt), price);
  assert.equal(await escrow(), 0n);
  assert.equal(await status(dot), 0);
});

test('two simultaneous claims for the same drawing settle exactly one mint', async () => {
  const { queued, mint, treasury, escrow, status } = await setup();
  const iter = await queued();
  await iter.next();
  const first = await mint(dot, 'Second');
  success(first);
  assert.equal(await escrow(), price);
  const transactions = [];
  for await (const tx of iter) transactions.push(tx);
  assert.equal(rejected({ transactions }), price);
  assert.equal(transactions.filter(t => t.inMessage?.info.dest.equals(treasury.address)).length, 0);
  assert.equal(await status(dot), 2);
  assert.equal(await escrow(), 0n);
});

test('validator enforces Canvas limits and rejects malformed bytes without leaking escrow', async () => {
  const { validator, read, mint, escrow, status } = await setup();
  const limits = await read(validator, 'get_limits');
  assert.equal(limits.readNumber(), canvasBudget.bytes);
  assert.equal(limits.readNumber(), canvasBudget.strokes);
  const excessive = Buffer.concat([dot, Buffer.alloc(canvasBudget.strokes)]);
  for (const bad of [Buffer.concat([dot, Buffer.of(176, 128, 0)]), excessive]) {
    assert.equal(rejected(await mint(bad, 'Bad', 1, 1, toNano('15'))), price);
    assert.equal(await status(bad), 0);
    assert.equal(await escrow(), 0n);
  }
});

test('validator rejects substituted bytes, malformed trees and oversized logical expansions', async () => {
  const { alice, controller, pricing, send, escrow, status } = await setup();
  const branch = (...refs) => refs.reduce((b, c) => b.storeRef(c), beginCell()).endCell();
  const leaf = contentTree(dot);
  let repeated = leaf;
  for (let i = 0; i < 5; i++) repeated = branch(repeated, repeated, repeated, repeated);
  for (const root of [
    contentTree(Buffer.from('564d4101e2', 'hex')),
    branch(),
    branch(leaf, leaf),
    beginCell().storeBit(true).endCell(),
    repeated,
  ]) {
    const art = beginCell().storeUint(hash(dot), 256).storeRef(root);
    const draft = branch(beginCell().storeStringTail('Test'), art);
    const request = beginCell()
      .storeUint(0x51554f54, 32)
      .storeAddress(controller)
      .storeUint(1, 64)
      .storeUint(1, 64)
      .storeRef(draft)
      .endCell();
    assert.equal(rejected(await send(alice, request, pricing, toNano('1'))), price);
    assert.equal(await escrow(), 0n);
    assert.equal(await status(dot), 0);
  }
});

// 335 vectors from x=0, with 9 bits of y, 4 of dx and 11 of signed dy.
// The row stream begins at byte 1015, just before a leaf boundary.
function fan(dots, covered = false) {
  const prefix = Buffer.from('564d4101fee22900490b', 'hex');
  const vectors = Buffer.alloc(335 * 3);
  for (let y = 0; y < 335; y++) {
    // Pair directions on longer tails so the canonical dot-work limit
    // permits reaching the compact and general index paths.
    const i = dots > 5 ? y >> 1 : y;
    const [dx, dy] = covered && y === 334 ? [2, -333] : [8 + (i % 8), 513 + i];
    const v = dy < 0 ? -2 * dy - 2 : 2 * dy - 1;
    vectors.writeUIntBE((y << 15) | (dx << 11) | v, 3 * y, 3);
  }
  return Buffer.concat([prefix, vectors, Buffer.of(0xf8), Buffer.alloc(dots - 1, 0xe0)]);
}

test('single-message capacity preflight distinguishes a complete lookahead from an indexed tail', async () => {
  const { controller } = await setup();
  for (const dots of [16, 17]) {
    const n = 32768 - dots;
    const bytes = Buffer.concat([
      Buffer.from(dots === 16 ? '564d4101fef2fd1f0100815d' : '564d4101fee2fd1f0100815d', 'hex'),
      Buffer.alloc(Math.floor(n / 2) - 1, 0xdd),
      n % 2 ? Buffer.of(0xd0) : Buffer.alloc(0),
      Buffer.of(255, 4, 0),
      Buffer.alloc(dots - 1),
    ]);
    const work = engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes);
    const mint = submission(bytes, controller, { handle: 'Probe', route: 1, revision: 1 });
    const quote = () => validationAllowance(engine.validator_plan, bytes, work, mint);
    assert.throws(() => validationAllowance(engine.validator_plan, bytes, work, mint, false), {
      mintCode: 'VALIDATOR_CAPACITY',
    });
    if (dots === 16) assert(quote() > 0n);
    else assert.throws(quote, { mintCode: 'VALIDATOR_CAPACITY' });
  }
});

test('baseline fan reserves only possible slopes and quotes the active Validator', async () => {
  // 8187 vectors (x,0)+(2,1) followed by five dots beyond every endpoint.
  const bytes = Buffer.concat([
    Buffer.from('564d4101fea2ff070100815d', 'hex'),
    Buffer.alloc(4092, 0xdd),
    Buffer.from('d0dfeb7f0020202020', 'hex'),
  ]);
  const f = await setup();
  const work = engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes);
  const mint = submission(bytes, f.controller, { handle: 'Dot', route: 1, revision: 1 });
  const estimate = validationCells(engine.validator_plan, bytes, work, mint);
  assert(estimate < 100 && validationCells(engine.validator_plan, bytes, work, mint, false) > 30000);
  assert(
    validationAllowance(engine.validator_plan, bytes, work, mint) * 3n <
      validationAllowance(engine.validator_plan, bytes, work, mint, false),
  );
  const stream = await holdScan(f, bytes);
  assert.equal((await capacity(f))[2], estimate);
  await finishStream(stream);
  assert.equal(await f.status(bytes), 2);
  assert.equal(await f.escrow(), 0n);
});

test('work quotes distinguish sparse fans, shared starts and indexed dots', () => {
  const counts = bytes => Array.from(engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes));
  const sparse = fan(4);
  const indexed = fan(9);
  assert.equal(counts(sparse)[4], 0);
  assert(allowance(sparse) < allowance(indexed) / 2n);
  // Two nonvertical vectors share a start, one is vertical. The other
  // two share the next start. All need direction or interval checks.
  const sharedStarts = Buffer.from('564d4101fe400008435b63be80', 'hex');
  assert.equal(counts(sharedStarts)[4], 5);
  const withoutIndex = Uint32Array.from(counts(sharedStarts));
  withoutIndex[4] = 0;
  assert(allowance(sharedStarts) > validationAllowance(engine.validator_plan, sharedStarts, withoutIndex));
});

test('concurrent sparse scans use bounded state across split rows; larger dot sets use the full index', async () => {
  const { chain, alice, controller, pricing, validator, escrow, status, treasury, mint } = await setup();
  const cells = async () => (await chain.getContract(validator)).account.account.storageStats.used.cells;
  const initial = await cells();
  const drawings = [fan(2), fan(4)];
  const streams = drawings.map((bytes, i) => {
    const data = beginCell().storeUint(hash(bytes), 256).storeRef(contentTree(bytes, 1016));
    const draft = beginCell()
      .storeRef(beginCell().storeStringTail('Fan' + i))
      .storeRef(data)
      .endCell();
    return chain.sendMessageIter(
      internal({
        from: alice.address,
        to: pricing,
        value: price + allowance(bytes),
        body: acceptQuote(controller, 1, 1, draft),
      }),
      { allowParallel: true },
    );
  });
  const active = await Promise.all(streams);
  let peak = initial,
    paid = 0,
    checkpoints = 0;
  while (active.length) {
    for (const stream of [...active]) {
      const { value: tx, done } = await stream.next();
      if (done) {
        active.splice(active.indexOf(stream), 1);
        continue;
      }
      assert(!tx.description.aborted);
      if (tx.inMessage?.info.dest.equals(treasury.address)) paid++;
      if (op(tx) === 0x5343414e) {
        checkpoints++;
        const size = await cells();
        if (size > peak) peak = size;
      }
    }
  }
  assert(checkpoints >= 2 && peak > initial && peak < initial + 100n);
  assert.equal(await cells(), initial);
  assert.equal(paid, 2);
  for (const bytes of drawings) assert.equal(await status(bytes), 2);

  // Nine dots require the full direction index; five through eight use the compact column scan.
  for (const n of [5, 8, 9]) {
    const indexed = fan(n);
    success(await mint(indexed, 'Indexed' + n));
    assert.equal(await status(indexed), 2);
  }
  const excessive = Buffer.concat([fan(5), Buffer.of(224)]);
  assert.throws(() => allowance(excessive), /dot work/);
  assert.equal(rejected(await mint(excessive, 'Excessive', 1, 1, toNano('3'))), price);
  for (const count of [2, 4, 5, 8, 9]) {
    const bad = fan(count, true); // last vector ends at the second dot (2,1)
    assert.throws(() => allowance(bad));
    assert.equal(rejected(await mint(bad, 'Covered', 1, 1, toNano('3'))), price);
    assert.equal(await status(bad), 0);
  }
  assert.equal(await escrow(), 0n);
});

test('32768 packed verticals mint with the work quote and retain rent', async t => {
  const { chain, mint, status, escrow, alice, collection, read } = await setup();
  // X steps 0,2,...,2 in two bits each. All other fields have width zero.
  const bytes = Buffer.concat([Buffer.from('564d4101fef9ff1f0200002a', 'hex'), Buffer.alloc(8191, 0xaa)]);
  assert.equal(bytes.length, 8203);
  const old = 340_000_000n + 600_000n * BigInt(bytes.length) + 65_000_000n;
  // Specialized vertical runs fit the previous byte-only quote. Keep
  // exercising a genuinely short quote before proving the saving.
  assert.equal(rejected(await mint(bytes, 'Low', 1, 1, 500_000_000n)), price);
  assert.equal(await escrow(), 0n);
  assert.equal(await status(bytes), 0);
  const before = await alice.getBalance();
  const receipt = await mint(bytes);
  success(receipt);
  assert.equal(await status(bytes), 2);
  assert.equal(await escrow(), 0n);
  const itemAddress = (await read(collection, 'get_nft_address_by_index', arg(hash(bytes)))).readAddress();
  const data = await read(itemAddress, 'get_drawing_bytes', arg(0n), arg(BigInt(bytes.length)));
  assert.deepEqual(Buffer.from(readDrawing(data.readCell(), bytes.length)), bytes);
  const balance = (await chain.getContract(itemAddress)).balance;
  const spent = before - (await alice.getBalance()) - price;
  assert(spent > 0n && spent < old && spent < allowance(bytes));
  t.diagnostic(
    `${bytes.length} bytes, ${allowance(bytes)} validation allowance, ${balance} Item storage: ${receipt.transactions.length} transactions, ${spent} nanotons above mint fee`,
  );
  chain.now += 365 * 24 * 60 * 60;
  const refill = await alice.send({ to: itemAddress, value: toNano('0.01') });
  success(refill);
  const rent = refill.transactions.find(t => t.inMessage?.info.dest.equals(itemAddress)).description.storagePhase
    .storageFeesCollected;
  assert(rent > 0n && rent * 100n <= balance && balance < rent * 101n);
  t.diagnostic(`Sandbox year of item rent: ${rent} nanotons; initial balance ${balance}`);
  assert.equal((await read(itemAddress, 'get_nft_data')).readNumber(), -1);
});
