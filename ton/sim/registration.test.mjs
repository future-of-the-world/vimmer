import { deployMintContracts, readQuote, drawingClasses, mintArtifacts } from './mint-simulation.mjs';
import { createChain } from './chain.mjs';
import { internal } from '@ton/sandbox';
import { submission } from '../protocol/drawing-validator.mjs';
import { itemStorage } from '../protocol/mint-pricing.mjs';
import { beginCell, toNano } from '@ton/core';
import assert from 'node:assert/strict';
import test from 'node:test';
import { reviewStorage, backupState, treasuryProposal } from '../worker/storage-review.mjs';
import { database } from './discovery-db.mjs';
import { Dictionary, contractAddress, Cell, storeShardAccount } from '@ton/core';
import { identity } from '../protocol/drawing-item.mjs';
import { registrarUpgrade } from '../protocol/registration-plan.mjs';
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
  const snap = chain.snapshot();
  const recover = () =>
    internal({
      from: alice.address,
      to: c.controller,
      createdAt: chain.now,
      value: toNano('0.25'),
      body: beginCell().storeUint(0x52435652, 32).storeUint(1, 64).storeAddress(alice.address).endCell(),
    });
  const treasuryPaid = txs =>
    messages(txs)
      .filter(m => m.info.dest.equals(treasury.address))
      .reduce((a, m) => a + m.info.value.coins, 0n);
  const wait = async (msg, until) => {
    const it = await chain.sendMessageIter(msg, { allowParallel: true });
    const arr = [];
    for await (const t of it) {
      arr.push(t);
      if (messages([t]).some(m => op(m) === until)) return { arr, it };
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
      '444f4e49': 'mint',
      46414354: 'mint',
      '53504c54': 'mint',
    })) {
      await chain.loadFrom(snap);
      chain.now = 1900000000;
      const { arr, it } = await wait(draw(), cut);
      assert.equal(await escrow(), price);
      chain.now += 172800;
      const res = await run(recover());
      assert.deepEqual(results(res), [expect]);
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
  await t.test(
    'full drawing and name registrars retain claims across upgrades and expand without moving records',
    async () => {
      await chain.loadFrom(snap);
      const keyFor = n => BigInt('0x' + beginCell().storeStringTail(n.toLowerCase()).endCell().hash().toString('hex'));
      const id0 = entries[0].id,
        key0 = keyFor('Unique');
      const dp = c.issuers.get(Number(id0 >> 252n)),
        np = c.names.get(Number(key0 >> 252n));
      const rootAddr = await nft(id0);
      async function locate(addr, key) {
        let depth = 0;
        for (; depth <= 64; depth++) {
          const r = await read(addr, 'locate', key),
            cell = r.readCellOpt(),
            next = r.readAddressOpt();
          if (!next) return { cell, depth, addr };
          addr = next;
        }
        throw Error('depth');
      }

      async function upgrade(to) {
        const a = await chain.getContract(to);
        const code = a.accountState.state.code;
        const body = registrarUpgrade(0, code, code);
        const send = from => run(internal({ from: from.address, to, body, value: toNano('0.1') }));
        assert((await send(bob))[0].description.aborted);
        assert(!(await send(admin))[0].description.aborted);
        assert((await send(admin))[0].description.aborted);
        assert.equal((await read(to, 'get_binding')).readNumber(), 1);
      }
      const check = async (i, name, depth) => {
        const id = entries[i].id,
          key = keyFor(name),
          a = await nft(id);
        const dr = await locate(c.issuers.get(Number(id >> 252n)), id),
          nr = await locate(c.names.get(Number(key >> 252n)), key);
        assert(dr.cell && nr.cell);
        assert.equal(dr.cell.beginParse().skip(64).loadUintBig(256), key);
        assert.equal(nr.cell.beginParse().loadUintBig(256), id);
        assert((await chain.getContract(a)).accountState.state.code.equals(c.codes.item));
        if (depth != null) assert.deepEqual([dr.depth, nr.depth], [depth, depth]);
        assert.equal(await escrow(), 0n);
      };

      const inline = { serialize: (v, b) => b.storeSlice(v.beginParse()), parse: s => s.asCell() };
      async function fill(address, names, size) {
        const account = await chain.getContract(address),
          state = account.account,
          root = state.account.storage.state.state,
          orig = root.data;
        const p = orig.beginParse();
        const h = p.loadBits(267 + 32 + 1 + 8 + 8),
          binding = p.loadMaybeRef();
        assert.equal(p.loadUint(14), 0);
        const map = Dictionary.empty(Dictionary.Keys.BigUint(256), inline);
        for (let i = 1n; i <= BigInt(size); i++) {
          const rand = keyFor('draw' + i),
            key = (((names ? key0 : id0) >> 252n) << 252n) | (rand & ((1n << 252n) - 1n));
          const b = beginCell();
          if (names) b.storeUint(rand, 256).storeUint(i, 64);
          else
            b.storeUint(i + 50000n, 64)
              .storeUint(rand, 256)
              .storeUint(i, 14)
              .storeUint(0, 41)
              .storeAddress(np);
          map.set(key, b.storeUint(i, 14).storeUint(0, 41).endCell());
        }
        root.data = beginCell()
          .storeBits(h)
          .storeMaybeRef(binding)
          .storeUint(size, 14)
          .storeUint(0, 64)
          .storeDict(null)
          .storeDict(map)
          .endCell();
        account.account = state;
      }

      await fill(dp, false, 16000);
      await fill(np, true, 16000);
      assert.deepEqual(results(await run(draw())), ['mint']);
      await check(0, 'Unique', 1);
      await upgrade(dp);
      await upgrade(np);
      assert(rootAddr.equals(await nft(id0)));
      await check(0, 'Unique', 1);
      assert.deepEqual(results(await run(draw(0, 'other', 2n))), ['refund']);
      assert.deepEqual(results(await run(draw(1, 'UNIQUE', 3n))), ['refund']);
      assert.equal(await escrow(), 0n);
    },
  );
});
