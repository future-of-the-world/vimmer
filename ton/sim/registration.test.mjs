import { claimCapacity, claimPage, lookupClaim } from '../protocol/claim-storage.mjs';
import {
  directoryArtifacts,
  fundWallets,
  walletTransfer,
  deployMintContracts,
  readQuote,
  drawingClasses,
  mintArtifacts,
} from './mint-simulation.mjs';
import { createChain } from './chain.mjs';
import { createShardAccount, internal } from '@ton/sandbox';
import { submission } from '../protocol/drawing-validator.mjs';
import { itemStorage } from '../protocol/mint-pricing.mjs';
import { beginCell, toNano, storeMessage } from '@ton/core';
import assert from 'node:assert/strict';
import test from 'node:test';
import { reviewClaimPages } from '../worker/claim-review.mjs';
import { reviewStorage, backupState, treasuryProposal } from '../worker/storage-review.mjs';
import { database } from './discovery-db.mjs';
import { Dictionary, contractAddress, Cell, storeShardAccount } from '@ton/core';
import { identity } from '../protocol/drawing-item.mjs';
import { readFileSync } from 'node:fs';
import { runTolkCompiler } from '@ton/tolk-js';
import { checkCollection } from '../protocol/verify-contracts.mjs';
import { registrationPlan, registrarUpgrade } from '../protocol/registration-plan.mjs';
import { stateCell, storageRenewal } from '../protocol/storage-renewal.mjs';
import { economicConfig } from './network-fees.mjs';
import { chainConfig } from './chain.mjs';
test('distributed registration, settlement and owner-preserving restoration', async t => {
  const chain = await createChain();
  chain.now = 1900000000;
  const [admin, treasury, alice, bob] = await Promise.all(
    ['admin', 'treasury', 'alice', 'bob'].map(x => chain.treasury(x)),
  );
  const price = 100000000n,
    c = await deployMintContracts(chain, { admin, treasury, price, distributed: true }),
    q = await readQuote(chain, c);
  const dot = drawingClasses((await mintArtifacts()).engine).dot;
  const entries = [dot.bytes(0), dot.bytes(1), dot.bytes(2)];
  const draw = (i = 0, name = 'Unique', token = 1n, user = alice) => {
    const d = entries[i],
      body = submission(d.bytes, c.controller, { id: d.id, handle: name, token, route: q.route, revision: q.revision });
    return internal({
      to: c.pricing,
      from: user.address,
      createdAt: chain.now,
      body,
      value: price + d.allowance + itemStorage(body, q.unit, q.itemCells),
    });
  };
  const op = m => (m?.body?.bits.length >= 32 ? m.body.beginParse().preloadUint(32).toString(16) : '-');
  const messages = txs => txs.flatMap(t => t.outMessages.values());
  const results = txs =>
    messages(txs)
      .filter(m => ['52454a32', '4d444f4e'].includes(op(m)))
      .map(m => {
        if (op(m) === '52454a32') assert.equal(m.info.value.coins, price);
        return op(m) === '52454a32' ? 'refund' : 'mint';
      });
  const run = async m => (await chain.sendMessage(m)).transactions;
  const read = async (to, method, ...args) =>
    (
      await chain.runGetMethod(
        to,
        method,
        args.map(value => ({ type: 'int', value })),
      )
    ).stackReader;
  const escrow = async () => (await read(c.controller, 'get_escrow')).readBigNumber();
  const nft = async id => (await read(c.collection, 'get_nft_address_by_index', id)).readAddress();
  for (const entry of entries) {
    const local = contractAddress(0, {
      code: Cell.fromBase64(c.config.initializer),
      data: identity(c.collection, entry.id, c.config.directory),
    });
    assert(local.equals(await nft(entry.id)));
  }
  await t.test('a commissioned directory requires the exact storage release', async () => {
    const verify = config =>
      checkCollection(c.collection, {
        config,
        expected: config.mintCode,
        state: async a => ({
          state: 'active',
          code: (await chain.getContract(a)).accountState.state.code.toBoc().toString('base64'),
        }),
        read: async (a, method) =>
          (await chain.runGetMethod(a, method)).stack.map(v => (v.type === 'int' ? v.value : v.cell)),
      });
    assert.equal((await verify(c.config)).codeCells, q.itemCells);
    await assert.rejects(
      verify({ ...c.config, directory: { ...c.config.directory, registrarsPerNamespace: 16 } }),
      /Overlapping registrar assignments/,
    );
    const swapped = c.config.directory.names.slice();
    swapped[0] = c.config.directory.issuers[0];
    await assert.rejects(
      verify({ ...c.config, directory: { ...c.config.directory, names: swapped } }),
      /Unexpected registrar assignment/,
    );
    await assert.rejects(
      verify({ ...c.config, directory: { ...c.config.directory, ledger: c.config.initializer } }),
      /Unexpected claim page code/,
    );
    await assert.rejects(
      verify({ ...c.config, directory: { ...c.config.directory, storageVersion: 2 } }),
      /Unknown registration storage/,
    );
  });
  await t.test('commissioning prices physical registrars, not logical prefixes', async () => {
    assert.equal(c.parts.length, 2);
    assert.equal(c.messages.length, 8);
    assert.equal(
      c.messages.reduce((total, m) => total + m.value, 0n),
      toNano('4.9'),
    );
    const codes = await directoryArtifacts();
    const plan = registrarsPerNamespace =>
      registrationPlan(codes, {
        admin: admin.address,
        treasury: treasury.address,
        network: 'testnet',
        release: 42,
        price,
        deadline: chain.now + 600,
        registrarsPerNamespace,
      });
    for (const n of [1, 2, 4, 8, 16]) {
      const group = plan(n);
      assert.equal(group.parts.length, 2 * n);
      assert.equal(new Set(group.parts.map(a => a.toRawString())).size, 2 * n);
      assert.equal(
        group.messages.reduce((total, m) => total + m.value, 0n),
        toNano('2.7') + BigInt(n) * toNano('2.2'),
      );
      for (const [kind, map] of [group.issuers, group.names].entries()) {
        assert.equal(map.size, 16);
        for (let i = 0; i < 16; i++) assert(map.get(i).equals(group.parts[kind * n + (i % n)]));
      }
      assert(group.ledger.equals(c.ledger));
    }
    for (const n of [0, 3, 32]) assert.throws(() => plan(n), /registrar count/);
    const original = plan(1);
    assert(original.collection.equals(c.collection));
    assert(original.controller.equals(c.controller));

    // An authorized commissioner still cannot bind a registrar to an
    // extra prefix which was not in that account's initial state.
    const snapshot = chain.snapshot();
    try {
      const partial = plan(2);
      const { to, init, value } = partial.messages[0];
      await admin.send({ to, init, value });
      partial.issuers.set(1, to);
      const route = beginCell()
        .storeDict(partial.issuers)
        .storeDict(partial.names)
        .storeRef(codes.installer)
        .storeRef(codes['registered-item'])
        .endCell();
      const wrong = new Cell({ bits: partial.binding.bits, refs: [route, partial.ledger] });
      const bind = async binding =>
        (
          await run(
            internal({
              from: admin.address,
              to,
              value: toNano('0.1'),
              body: beginCell().storeUint(0x42494e44, 32).storeRef(binding).endCell(),
            }),
          )
        )[0];
      assert((await bind(wrong)).description.aborted);
      assert(!(await bind(partial.binding)).description.aborted);
      assert.equal((await read(to, 'locate', 0n)).readCellOpt(), null);
      await assert.rejects(read(to, 'locate', 1n << 252n));
    } finally {
      await chain.loadFrom(snapshot);
    }
  });
  const snap = chain.snapshot();
  const recover = (seq = 1) =>
    internal({
      from: alice.address,
      to: c.controller,
      createdAt: chain.now,
      value: toNano('0.25'),
      body: beginCell().storeUint(0x52435652, 32).storeUint(seq, 64).storeAddress(alice.address).endCell(),
    });
  const treasuryPaid = txs =>
    messages(txs)
      .filter(m => m.info.dest.equals(treasury.address))
      .reduce((a, m) => a + m.info.value.coins, 0n);
  const wait = async (msg, until, occurrence = 1) => {
    const it = await chain.sendMessageIter(msg, { allowParallel: true });
    const arr = [];
    for await (const t of it) {
      arr.push(t);
      if (messages([t]).some(m => op(m) === until) && --occurrence === 0) return { arr, it };
    }
    throw Error('missing ' + until + ' ' + messages(arr).map(op));
  };
  await t.test('each interruption settles once despite replay and competing claims', async () => {
    for (const [cut, expect] of Object.entries({
      49534654: 'refund',
      '434c414d': 'refund',
      '43414e53': 'refund',
      '494e5354': 'refund',
      50524550: 'mint',
      '434d4954': 'mint',
      53454144: 'mint',
      '4f50454e': 'mint',
      50414745: 'mint',
      '4c475231': 'mint',
      '4c475341': 'mint',
      '4f50454e:2': 'mint',
      '50414745:2': 'mint',
      '4c475231:2': 'mint',
      '4c475341:2': 'mint',
      '434c414d:2': 'mint',
      '43414e53:2': 'mint',
      '444f4e49': 'mint',
      46414354: 'mint',
      '53504c54': 'mint',
    })) {
      await chain.loadFrom(snap);
      chain.now = 1900000000;
      const [boundary, n] = cut.split(':');
      const { arr, it } = await wait(draw(), boundary, Number(n ?? 1));
      assert.equal(await escrow(), price);
      chain.now += 172800;
      const res = await run(recover());
      assert.deepEqual(results(res), [expect], cut);
      assert.equal(await escrow(), 0n);
      const late = [];
      for await (const t of it) late.push(t);
      const again = await run(recover());
      assert.deepEqual(results([...late, ...again]), []);
      assert.equal(treasuryPaid([...arr, ...res, ...late, ...again]), treasuryPaid(res));
      const a = await chain.getContract(await nft(entries[0].id));
      if (expect === 'mint') {
        assert(a.accountState.state.code.equals(c.codes.item));
        assert(treasuryPaid(res) > 0n);
      } else {
        assert(!a.accountState?.state?.code?.equals(c.codes.item));
        assert.equal(treasuryPaid(res), 0n);
      }
      const retry = await run(draw(0, 'Unique', 2n, bob));
      assert.deepEqual(results(retry), [expect === 'mint' ? 'refund' : 'mint']);
      assert.equal(await escrow(), 0n);
    }
    for (const same of [true, false]) {
      await chain.loadFrom(snap);
      chain.now = 1900000000;
      const streams = await Promise.all(
        [draw(), draw(same ? 0 : 1, same ? 'Different' : 'UNIQUE', 2n, bob)].map(m =>
          chain.sendMessageIter(m, { allowParallel: true }),
        ),
      );
      let arr = [],
        more = true;
      while (more) {
        more = false;
        for (const it of streams) {
          const v = await it.next();
          if (!v.done) {
            arr.push(v.value);
            more = true;
          }
        }
      }
      assert.deepEqual(results(arr).sort(), ['mint', 'refund']);
      assert.equal(await escrow(), 0n);
    }
  });
  await t.test('restoring either side of Commit cannot release the price twice', async () => {
    const large = drawingClasses((await mintArtifacts()).engine).large.bytes(0);
    const id = large.id;
    const body = submission(large.bytes, c.controller, {
      id,
      handle: 'Wide',
      token: 1n,
      route: q.route,
      revision: q.revision,
    });
    for (const cut of ['434d4954', '53454144']) {
      await chain.loadFrom(snap);
      const { it } = await wait(
        internal({
          to: c.pricing,
          from: alice.address,
          createdAt: chain.now,
          body,
          value: price + large.allowance + itemStorage(body, q.unit, q.itemCells),
        }),
        cut,
      );
      const address = await nft(id);
      const account = await chain.getContract(address);
      const backup = stateCell(account.accountState.state);
      account.balance = 1n;
      chain.now += 10 * 31536000;
      await run(internal({ from: bob.address, to: address, value: 2000000n, bounce: true }));
      assert.equal(account.accountState.type, 'frozen');
      assert.equal(await escrow(), price);
      const { init, value, bounce } = storageRenewal({
        address,
        account: account.account.account,
        backup,
        now: chain.now,
        schedule: economicConfig(chainConfig()).storage,
      });
      await run(internal({ to: address, from: bob.address, stateInit: init, value, bounce }));
      assert.equal(account.accountState.type, 'active');
      assert.deepEqual(results(await run(recover())), ['mint']);
      assert.equal(await escrow(), 0n);
      const late = [];
      for await (const tx of it) late.push(tx);
      assert.deepEqual(results(late), []);
      assert.equal(treasuryPaid(late), 0n);
      assert(account.accountState.state.code.equals(c.codes.item));
    }
  });
  await t.test('a sponsor cannot revert a sale when restoring a frozen Item', async () => {
    await chain.loadFrom(snap);
    assert.deepEqual(results(await run(draw())), ['mint']);
    const address = await nft(entries[0].id),
      account = await chain.getContract(address);
    const old = stateCell(account.accountState.state);
    const sell = () =>
      run(
        internal({
          from: alice.address,
          to: address,
          value: toNano('0.3'),
          body: beginCell()
            .storeUint(0x5fcc3d14, 32)
            .storeUint(7, 64)
            .storeAddress(bob.address)
            .storeAddress(alice.address)
            .storeBit(false)
            .storeCoins(0)
            .storeBit(false)
            .endCell(),
        }),
      );
    assert(!(await sell())[0].description.aborted);
    const backup = stateCell(account.accountState.state);
    const schedule = economicConfig(chainConfig(process.env.VIMMER_TON_CONFIG ?? 'bundled')).storage;
    const plan = backup =>
      storageRenewal({ account: account.account.account, address, backup, schedule, now: chain.now });
    assert.equal(plan(backup), null);
    account.balance = 1n;
    const topup = plan(backup);
    assert(topup.value > 0n && !topup.bounce && !topup.init);
    // Simulate an interrupted sponsor and a storage price rise.
    const rates = Dictionary.loadDirect(
      Dictionary.Keys.Int(32),
      Dictionary.Values.Cell(),
      chainConfig(process.env.VIMMER_TON_CONFIG ?? 'bundled'),
    );
    const epoch = chain.now;
    const cell = beginCell()
      .storeUint(204, 8)
      .storeUint(epoch, 32)
      .storeUint(0, 64)
      .storeUint(13500, 64)
      .storeUint(5000, 64)
      .storeUint(50000, 64)
      .endCell();
    const dict = Dictionary.loadDirect(
      Dictionary.Keys.Uint(32),
      { serialize: (c, b) => b.storeSlice(c.beginParse()), parse: s => s.asCell() },
      rates.get(18),
    );
    dict.set(epoch, cell);
    rates.set(18, beginCell().storeDictDirect(dict).endCell());
    const next = beginCell().storeDictDirect(rates).endCell();
    schedule.push(economicConfig(next).storage.at(-1));
    chain.setConfig(next);
    chain.now += 2 * 31536000;
    await run(internal({ from: alice.address, to: address, bounce: true, value: 1000000n }));
    assert.equal(account.accountState.type, 'frozen');
    assert.throws(() => plan(old), /archive mismatch/);
    const db = database(t);
    const key = entries[0].id.toString(16).padStart(64, '0');
    const hash = backup.hash().toString('hex');
    const files = new Map();
    const bucket = { put: async (k, v) => files.set(k, v), get: async k => new Response(files.get(k)) };
    await backupState(bucket, hash, backup.toBoc().toString('base64'));
    db.prepare("INSERT INTO registered_items(id,address,registered_lt) VALUES(?,?,'1')")
      .bind(key, address.toRawString())
      .run();
    db.prepare("INSERT INTO item_rent(id,lt,state) VALUES(?,'1',?)").bind(key, hash).run();
    const snapshot = {
      block: { time: chain.now, rate: schedule.at(-1) },
      schedule,
      account: async () => beginCell().store(storeShardAccount(account.account)).endCell(),
    };
    const request = { db, bucket, snapshot, treasury: treasury.address, limit: toNano('10') };
    await reviewStorage(db, bucket, async () => snapshot);
    await assert.rejects(treasuryProposal({ ...request, limit: 1n }), /budget/);
    const proposal = await treasuryProposal(request);
    assert(proposal.from.equals(treasury.address));
    const { to, init, value, bounce } = proposal.message;
    assert.equal(bounce, false);
    await run(internal({ from: treasury.address, to, value, bounce, stateInit: init }));
    assert.equal(account.accountState.type, 'active');
    assert(stateCell(account.accountState.state).equals(backup));
    assert.equal(await treasuryProposal(request), null);
    assert((await sell())[0].description.aborted);
    const data = await read(address, 'get_nft_data');
    data.readBigNumber();
    data.readBigNumber();
    data.readAddress();
    assert(data.readAddress().equals(bob.address));
    assert.equal(plan(backup), null);
  });
  const keyFor = n => BigInt('0x' + beginCell().storeStringTail(n.toLowerCase()).endCell().hash().toString('hex'));
  const id0 = entries[0].id,
    key0 = keyFor('Unique');
  const dp = c.issuers.get(Number(id0 >> 252n)),
    np = c.names.get(Number(key0 >> 252n));
  async function locate(address, key) {
    let generation = 0n;
    for (let depth = 0; depth <= 64; depth++) {
      const s = await read(address, 'locate', key, ...(depth ? [generation] : []));
      const cell = s.readCellOpt(),
        next = s.readAddressOpt(),
        birth = s.readBigNumber();
      if (!next) return { cell, address, depth, generation };
      assert(birth > 0n);
      generation = birth;
      address = next;
    }
    throw Error('registration path too deep');
  }
  async function records(id, key, depth) {
    const dr = await locate(dp, id),
      nr = await locate(np, key);
    assert.deepEqual([dr.depth, nr.depth], [depth, depth]);
    for (const [record, other] of [
      [dr, key],
      [nr, id],
    ]) {
      const { cell, address } = record;
      assert.equal(cell.bits.length, 375);
      assert.equal(cell.refs.length, 0);
      assert.equal(cell.beginParse().loadUintBig(256), other);
      assert((await chain.getContract(address)).accountState.state.code.equals(c.codes.page));
    }
    assert.equal(dr.cell.beginParse().skip(256).loadUintBig(64), nr.cell.beginParse().skip(256).loadUintBig(64));
    assert.equal(await escrow(), 0n);
    return [dr, nr];
  }

  await t.test('one pair keeps all 32 page roots distinct and each prefix independently readable', async () => {
    await chain.loadFrom(snap);
    const drawings = new Map(),
      names = new Map();
    for (let i = 200; i < 2000 && (drawings.size < 16 || names.size < 16); i++) {
      const d = dot.bytes(i),
        handle = 'Slot' + i;
      drawings.set(Number(d.id >> 252n), d);
      names.set(Number(keyFor(handle) >> 252n), handle);
    }
    assert.equal(drawings.size, 16);
    assert.equal(names.size, 16);
    const start = entries.length;
    try {
      for (let slot = 0; slot < 16; slot++) {
        const d = drawings.get(slot);
        entries.push(d);
        assert.deepEqual(results(await run(draw(start + slot, names.get(slot), BigInt(slot + 1)))), ['mint']);
      }
      const roots = new Set();
      for (let slot = 0; slot < 16; slot++) {
        const d = drawings.get(slot),
          handle = names.get(slot);
        const pair = await records(d.id, keyFor(handle), 1);
        for (const record of pair) roots.add(record.address.toRawString());
      }
      assert.equal(roots.size, 32);
      assert.deepEqual(results(await run(draw(start, 'AlreadyDrawn', 17n))), ['refund']);
      assert.deepEqual(results(await run(draw(0, names.get(15).toUpperCase(), 18n))), ['refund']);
      assert.equal(await escrow(), 0n);
    } finally {
      entries.length = start;
    }
  });

  await t.test('a reinitialized ledger is not proof of absence and cannot authorize a duplicate', async () => {
    for (const byName of [false, true]) {
      await chain.loadFrom(snap);
      const issued = await run(draw());
      assert.deepEqual(results(issued), ['mint']);
      const parent = byName ? np : dp,
        key = byName ? key0 : id0;
      const { address, generation } = await locate(parent, key);
      const open = messages(issued).find(m => op(m) === '4f50454e' && m.info.dest.equals(address));
      assert(contractAddress(0, open.init).equals(address));
      await chain.setShardAccount(address, createShardAccount({ address, ...open.init, balance: toNano('0.2') }));
      // A delayed open can initialize the blank account but its parent
      // already remembers the generation that contained the registration.
      const reopened = await run(internal({ from: parent, to: address, body: open.body, value: toNano('0.1') }));
      assert(reopened.some(tx => tx.inMessage?.info.dest.equals(parent) && tx.description.aborted));
      await assert.rejects(read(address, 'locate', key, generation));
      await assert.rejects(locate(parent, key));
      const competing = byName ? draw(1, 'UNIQUE', 2n) : draw(0, 'Different', 2n);
      const pending = await run(competing);
      assert.deepEqual(results(pending), []);
      assert.equal(await escrow(), price);
      // Only this storage path is unavailable. An unrelated drawing and
      // name on the same pair of registrars must still settle.
      let independent;
      for (let i = 30; i < 100; i++) {
        const d = dot.bytes(i);
        if (d.id >> 252n !== id0 >> 252n) {
          independent = d;
          break;
        }
      }
      assert(independent);
      let handle = 'Other';
      while (keyFor(handle) >> 252n === key0 >> 252n) handle += 'X';
      entries.push(independent);
      try {
        assert.deepEqual(results(await run(draw(entries.length - 1, handle, 3n, bob))), ['mint']);
      } finally {
        entries.pop();
      }
      chain.now += 172800;
      const refund = await run(recover(2));
      assert.deepEqual(results(refund), ['refund']);
      assert.equal(treasuryPaid(refund), 0n);
      assert.equal(await escrow(), 0n);
    }
  });

  await t.test('no permanent records before installation; both ledgers reject a conflicting append', async () => {
    await chain.loadFrom(snap);
    const { it } = await wait(draw(), '494e5354');
    assert.equal((await locate(dp, id0)).cell, null);
    assert.equal((await locate(np, key0)).cell, null);
    for await (const tx of it) assert(!tx.description.aborted);
    const [drawing, name] = await records(id0, key0, 1);
    for (const [record, key, parent] of [
      [drawing, id0, dp],
      [name, key0, np],
    ]) {
      const { address, generation, cell } = record;
      const before = (await chain.getContract(address)).accountState.state.data;
      const change = async (from, birth) =>
        run(
          internal({
            from,
            to: address,
            value: toNano('0.04'),
            body: beginCell()
              .storeUint(0x4c475231, 32)
              .storeUint(key, 256)
              .storeBit(true)
              .storeUint(123, 256)
              .storeUint(99, 64)
              .storeUint(birth, 64)
              .storeRef(beginCell())
              .endCell(),
          }),
        );
      assert((await change(bob.address, generation))[0].description.aborted);
      assert((await change(parent, generation + 1n))[0].description.aborted);
      await assert.rejects(read(address, 'locate', key, generation + 1n));
      // Even the authorized parent cannot replace an existing fact.
      const reply = (await change(parent, generation))[0];
      assert(!reply.description.aborted);
      assert(reply.outMessages.get(0).body.refs[1].equals(cell));
      assert(before.equals((await chain.getContract(address)).accountState.state.data));
    }
  });

  await t.test(
    'a different registrar implementation resumes an interrupted append and preserves both records',
    async () => {
      await chain.loadFrom(snap);
      const rootAddr = await nft(id0);
      const entrypointFileName = 'contracts/nft/mint/registrar.tolk';
      const compiled = await runTolkCompiler({
        entrypointFileName,
        fsReadCallback: file => {
          const source = readFileSync(new URL('../' + file, import.meta.url), 'utf8');
          return file === entrypointFileName ? source + '\nget fun revision_probe():int {return 2;}\n' : source;
        },
      });
      assert.equal(compiled.status, 'ok', compiled.message);
      const next = Cell.fromBase64(compiled.codeBoc64);
      async function upgrade(to) {
        const code = (await chain.getContract(to)).accountState.state.code;
        assert(!code.equals(next));
        // The fixture is not a production release: the planner must refuse it.
        assert.throws(() => registrarUpgrade(0, code, next), /Unexpected/);
        const body = beginCell()
          .storeUint(0x55504752, 32)
          .storeUint(0, 32)
          .storeBuffer(code.hash())
          .storeRef(next)
          .endCell();
        const send = from => run(internal({ from: from.address, to, body, value: toNano('0.1') }));
        assert((await send(bob))[0].description.aborted);
        assert(!(await send(admin))[0].description.aborted);
        assert((await send(admin))[0].description.aborted);
        assert.equal((await read(to, 'revision_probe')).readNumber(), 2);
      }
      const { it } = await wait(draw(), '4c475341', 2);
      const before = [await locate(dp, id0), await locate(np, key0)];
      await upgrade(dp);
      await upgrade(np);
      chain.now += 172800;
      assert.deepEqual(results(await run(recover())), ['mint']);
      const delayed = [];
      for await (const tx of it) delayed.push(tx);
      assert.deepEqual(results(delayed), []);
      assert(rootAddr.equals(await nft(id0)));
      const after = await records(id0, key0, 1);
      for (const [i, r] of after.entries()) {
        assert(r.cell.equals(before[i].cell));
        assert(r.address.equals(before[i].address));
      }
      assert.deepEqual(results(await run(draw(0, 'Other', 2n))), ['refund']);
      assert.deepEqual(results(await run(draw(1, 'UNIQUE', 3n))), ['refund']);
      assert.equal(await escrow(), 0n);
    },
  );

  await t.test('full immutable pages expand without moving the first pair or admitting duplicates', async () => {
    await chain.loadFrom(snap);
    assert.deepEqual(results(await run(draw())), ['mint']);
    const [drawing, name] = await records(id0, key0, 1);
    const inline = { serialize: (v, b) => b.storeSlice(v.beginParse()), parse: s => s.asCell() };
    async function fill(page, key) {
      const account = await chain.getContract(page.address),
        state = account.account,
        root = state.account.storage.state.state;
      const p = root.data.beginParse();
      const header = p.loadBits(64 + 1 + 267 + 8 + 9);
      assert.equal(p.loadUint(14), 1);
      const map = p.loadDict(Dictionary.Keys.BigUint(256), inline);
      for (let i = 2n; i <= BigInt(claimCapacity); i++) {
        const rand = keyFor('draw' + i),
          k = ((key >> 252n) << 252n) | (rand & ((1n << 252n) - 1n));
        map.set(
          k,
          beginCell()
            .storeUint(rand, 256)
            .storeUint(i + 50000n, 64)
            .storeUint(i, 14)
            .storeUint(0, 41)
            .endCell(),
        );
      }
      assert.equal(map.size, claimCapacity);
      root.data = beginCell().storeBits(header).storeUint(map.size, 14).storeDict(map).endCell();
      account.account = state;
    }
    await fill(drawing, id0);
    await fill(name, key0);
    for (let i = 3; i < 2048; i++) {
      const d = dot.bytes(i);
      if (d.id >> 252n === id0 >> 252n) {
        entries.push(d);
        break;
      }
    }
    assert.equal(entries.length, 4);
    let handle = '';
    for (let i = 0; !handle; i++) if (keyFor('N' + i) >> 252n === key0 >> 252n) handle = 'N' + i;
    assert.deepEqual(results(await run(draw(3, handle, 2n))), ['mint']);
    await records(entries[3].id, keyFor(handle), 2);
    const [oldDrawing, oldName] = await records(id0, key0, 1);
    assert(oldDrawing.cell.equals(drawing.cell) && oldName.cell.equals(name.cell));
    const pageRef = { address: drawing.address, parent: dp, key: id0, generation: drawing.generation, depth: 4 };
    const ledger = await chain.getContract(drawing.address);
    const decoded = claimPage(pageRef, ledger.accountState.state);
    assert.equal(decoded.entries.size, claimCapacity);
    assert.equal(decoded.entries.get(id0).counterpart, key0);
    assert.equal(decoded.pages.length, 1);
    const leaf = decoded.pages[0];
    const page = claimPage(leaf, (await chain.getContract(leaf.address)).accountState.state);
    assert.equal(page.entries.get(entries[3].id).counterpart, keyFor(handle));
    const claim = await lookupClaim(
      async (a, m, args) => {
        const s = await read(a, m, ...args);
        return [s.readCellOpt(), s.readAddressOpt(), s.readBigNumber()];
      },
      c.config.directory.ledger,
      dp,
      entries[3].id,
    );
    assert.deepEqual(claim, page.entries.get(entries[3].id));
    assert.throws(
      () => claimPage({ ...pageRef, generation: pageRef.generation + 1n }, ledger.accountState.state),
      /generation/,
    );

    // Keep a full page and all sixteen distinct child generation markers
    // inside one wallet transfer, not just within TON's account size limit.
    const normal = chain.snapshot();
    const state = ledger.account,
      root = state.account.storage.state.state;
    const s = root.data.beginParse();
    const birth = s.loadUintBig(64),
      children = s.loadDict(Dictionary.Keys.Uint(8), Dictionary.Values.BigUint(64));
    for (let i = 0; i < 16; i++) if (!children.has(i)) children.set(i, BigInt(i + 1));
    root.data = beginCell().storeUint(birth, 64).storeDict(children).storeSlice(s).endCell();
    ledger.account = state;
    const backup = stateCell(ledger.accountState.state);
    assert.equal(claimPage(pageRef, ledger.accountState.state).pages.length, 16);
    const db = database(t);
    const files = new Map();
    const bucket = { put: async (k, v) => files.set(k, v), get: async k => new Response(files.get(k)) };
    const schedule = economicConfig(chainConfig()).storage;
    const snapshot = {
      block: { time: chain.now, rate: schedule.at(-1) },
      schedule,
      account: async address =>
        beginCell()
          .store(storeShardAccount((await chain.getContract(address)).account))
          .endCell(),
      claimRoot: async (parent, key) => {
        const root = await read(parent, 'locate', key);
        assert.equal(root.readCellOpt(), null);
        const address = root.readAddressOpt(),
          generation = root.readBigNumber();
        return address ? { address, generation } : null;
      },
    };
    const review = () => reviewClaimPages(db, bucket, async () => snapshot, c.config.directory);
    await review();
    const stored = () =>
      db.prepare('SELECT * FROM claim_pages WHERE address=?').bind(drawing.address.toRawString()).first();
    const prioritize = () =>
      db.prepare('UPDATE claim_pages SET review=-1 WHERE address=?').bind(drawing.address.toRawString()).run();
    if (!stored().state) {
      prioritize();
      await review();
    }
    assert.equal(stored().state, backup.hash().toString('hex'));
    assert.equal(
      db.prepare('SELECT count(*) n FROM claim_pages WHERE parent=?').bind(drawing.address.toRawString()).first().n,
      16,
    );
    ledger.balance = 1n;
    chain.now += 2 * 31536000;
    await run(internal({ from: bob.address, to: drawing.address, value: 1000000n, bounce: true }));
    assert.equal(ledger.accountState.type, 'frozen');
    const [sponsor] = await fundWallets(chain, 1, { funder: admin });
    snapshot.block.time = chain.now;
    prioritize();
    await review();
    assert.equal(stored().status, 'frozen');
    const { message } = await treasuryProposal({
      db,
      bucket,
      snapshot,
      treasury: sponsor.address,
      limit: toNano('5'),
      claimPages: true,
    });
    assert(message.to.equals(drawing.address) && message.init);
    assert.equal(message.bounce, false);
    const signed = await walletTransfer(sponsor, { ...message, expireAt: chain.now + 60 });
    const envelope = beginCell().store(storeMessage(signed)).endCell();
    const size = envelope.toBoc({ idx: true }).length;
    t.diagnostic('Full page W5 restoration: ' + size + ' bytes, depth ' + envelope.depth());
    assert(size <= 65535 && envelope.depth() <= 512);
    const txs = await run(signed);
    assert(txs.some(tx => tx.inMessage?.info.dest.equals(drawing.address) && !tx.description.aborted));
    assert.equal(ledger.accountState.type, 'active');
    assert(stateCell(ledger.accountState.state).equals(backup));
    assert.equal(claimPage(pageRef, ledger.accountState.state).entries.size, claimCapacity);
    await chain.loadFrom(normal);
    assert.deepEqual(results(await run(draw(3, 'Other', 3n))), ['refund']);
    assert.deepEqual(results(await run(draw(1, handle.toUpperCase(), 4n))), ['refund']);
    assert.equal(await escrow(), 0n);
  });
});
