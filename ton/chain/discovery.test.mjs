import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import { Address, beginCell, contractAddress } from '@ton/core';
import { artwork, identity } from '../protocol/drawing-item.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { nodeEngine } from '../build/data-engine.mjs';
import { engineBindings } from '../worker/engine-bindings.mjs';
import { database as bindings, drawingRequest } from '../worker/drawing-store.mjs';
import { galleryReader } from '../gallery/gallery-reader.mjs';

const engine = nodeEngine();
const { drawing_id } = canvasEngine();
const initializer = beginCell().storeUint(42, 8).endCell();
const collection = new Address(0, Buffer.alloc(32, 1));
const itemCode = beginCell().storeUint(44, 8).endCell();
const config = {
  network: 'testnet',
  vimmersAddress: collection.toRawString(),
  collectionCodeHash: initializer.hash().toString('hex'),
  initializer: initializer.toBoc().toString('base64'),
  mintCode: { initializer: initializer.hash().toString('hex'), item: itemCode.hash().toString('hex') },
};
const scope = 'testnet:' + config.vimmersAddress;

// Exercise the real schema and atomic D1 batch boundary without a cloud account.
function database(t) {
  const db = new DatabaseSync(':memory:');
  t.after(() => db.close());
  db.exec(readFileSync(new URL('./discovery.sql', import.meta.url), 'utf8'));
  return {
    prepare(sql) {
      const stmt = db.prepare(sql);
      let args = [];
      return {
        bind(...values) {
          args = values;
          return this;
        },
        first: () => stmt.get(...args),
        all: () => ({ results: stmt.all(...args) }),
        run: () => stmt.run(...args),
      };
    },
    batch(statements) {
      db.exec('BEGIN');
      try {
        statements.forEach(s => {
          s.run();
        });
        db.exec('COMMIT');
      } catch (error) {
        db.exec('ROLLBACK');
        throw error;
      }
    },
  };
}

const lt = n => (n ? String(9007199254740992n + BigInt(n)) : '0');
const hash = n => Buffer.alloc(32, n).toString('base64');
function transaction(n, id, accepted = true) {
  const body = beginCell()
    .storeUint(0x444f4e49, 32)
    .storeUint(n, 64)
    .storeUint(id, 256)
    .storeMaybeRef(accepted ? beginCell().storeUint(1, 1).endCell() : null)
    .endCell();
  return {
    account: config.vimmersAddress,
    lt: lt(n),
    hash: hash(n),
    prev_trans_lt: lt(n - 1),
    prev_trans_hash: hash(n - 1),
    finality: 2,
    out_msgs: [
      {
        source: config.vimmersAddress,
        opcode: '0x444f4e49',
        message_content: { body: body.toBoc().toString('base64') },
      },
    ],
  };
}

function account(address, code, data, n) {
  return {
    address: address.toRawString(),
    status: 'active',
    code_boc: code.toBoc().toString('base64'),
    data_boc: data.toBoc().toString('base64'),
    code_hash: code.hash().toString('base64'),
    data_hash: data.hash().toString('base64'),
    last_transaction_lt: lt(n),
    last_transaction_hash: hash(n),
  };
}
const bytes = Buffer.from('564d4101e0', 'hex');
const key = Buffer.from(drawing_id(bytes)).toString('hex');
const id = BigInt('0x' + key);
const address = contractAddress(0, { code: initializer, data: identity(collection, id) });
function item(n) {
  const { descriptor, content } = artwork(bytes, 'Cat_1');
  return account(
    address,
    itemCode,
    beginCell()
      .storeAddress(collection)
      .storeUint(id, 256)
      .storeUint(1, 64)
      .storeAddress(new Address(0, Buffer.alloc(32, n)))
      .storeRef(descriptor)
      .storeRef(content)
      .endCell(),
    n,
  );
}

test('real WASM, D1 and gallery: one shared batch, atomic recovery and no provider reads on browsing', async t => {
  const DB = database(t);
  const calls = [];
  let history = [transaction(1, id), transaction(2, 2n, false)],
    state = item(2),
    writes = 0;
  const batch = DB.batch;
  DB.batch = statements => {
    writes++;
    batch(statements);
  };
  const files = new Map();
  let fail = true;
  const DRAWINGS = {
    async put(key, value) {
      if (key.endsWith('.webp') && fail) throw Error('upload failed');
      if (files.has(key)) return null;
      files.set(key, value);
      return {};
    },
    async get(key) {
      return new Response(files.get(key));
    },
  };
  const io = engineBindings(
    config,
    { DB, DRAWINGS },
    async url => {
      const u = new URL(url);
      calls.push(u);
      if (u.pathname.endsWith('/transactions')) return Response.json({ transactions: history });
      assert.equal(u.pathname, '/api/v3/accountStates');
      const accounts = [];
      const addresses = u.searchParams.getAll('address');
      assert.equal(new Set(addresses).size, addresses.length);
      if (addresses.includes(collection.toRawString())) accounts.push(account(collection, initializer, initializer, 2));
      if (addresses.includes(address.toRawString())) accounts.push({ ...state });
      if (u.searchParams.get('include_boc') === 'false')
        for (const a of accounts) {
          delete a.code_boc;
          delete a.data_boc;
        }
      return Response.json({ accounts: accounts.reverse() });
    },
    undefined,
    undefined,
    data => data,
  );
  // A failed supplementary service measurement cannot block discovery.
  const tick = (now, hints = []) =>
    engine.synchronize_collection(
      {
        async invoke(op, args) {
          if (op === 'measure') throw Error('unavailable');
          if (op === 'warning') return '';
          return io.invoke(op, args);
        },
      },
      JSON.stringify(config),
      now,
      '',
      JSON.stringify(hints),
    );
  assert.equal(engine.interval_ms(), 5000);
  history[1].prev_trans_hash = hash(7);
  await assert.rejects(tick(5), /inconsistent collection history/);
  assert.equal(writes, 0);
  history[1].prev_trans_hash = hash(1);
  await assert.rejects(tick(10, [key]), /upload failed/);
  assert.equal(writes, 0);
  fail = false;
  await tick(10, [key, key]);
  assert.equal(writes, 1);
  assert.equal(calls.at(-1).searchParams.get('include_boc'), 'true');
  calls.length = 0;
  await tick(15, [key]);
  assert.equal(writes, 2);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].searchParams.get('include_boc'), 'false');
  const env = { DB, SEARCH_LIMIT: { limit: () => ({ success: true }) } };
  const fetcher = (url, options) =>
    url.startsWith('https://preview.vimmer.dev/')
      ? new Response(files.get(url.split('/').pop()))
      : drawingRequest(new Request('https://vimmer.dev' + url, options), env, scope, engine);
  const reader = galleryReader(config, drawing_id, fetcher);
  const { items } = await reader.page();
  assert.equal(items.length, 1);
  assert.equal(items[0].handle, 'Cat_1');
  assert.equal(items[0].ownerKey, '0:' + '02'.repeat(32));
  assert.deepEqual(Buffer.from((await reader.confirmedMint(id)).bytes), bytes);
  assert.equal((await reader.search('cat_')).items[0].id, key);
  assert.equal(calls.length, 1);
  state = item(3);
  await tick(20);
  assert.deepEqual(calls.at(-1).searchParams.getAll('address'), [address.toRawString()]);
  assert.equal((await reader.page(0, items[0].ownerKey)).items.length, 0);
  state = item(2);
  await tick(25);
  assert.equal((await reader.page()).items[0].ownerKey, '0:' + '03'.repeat(32));
  const page = await (await fetcher('/api/gallery')).json();
  assert.equal(page.rows[0].stale, 1);
  assert.equal(page.ownersCheckedSince, 20);
  state = item(3);
  await tick(30);
  assert.equal(DB.prepare('SELECT stale FROM registered_items').first().stale, 0);
  assert.equal(files.size, 2);
});

test('literal prefix search is bounded, scope checked and paginated', async t => {
  const DB = database(t);
  const env = { DB, SEARCH_LIMIT: { limit: ({ key }) => ({ success: key !== 'limited' }) } };
  const find = (q, ip = 'client', target = scope) =>
    drawingRequest(
      new Request('https://vimmer.dev/api/search?q=' + q, { headers: { 'CF-Connecting-IP': ip } }),
      env,
      target,
      engine,
    );
  for (const q of [
    '',
    'a'.repeat(65),
    'cat%25',
    'cat&after=dog',
    'cat&limit=0',
    'cat&limit=101',
    'cat&limit=2&limit=3',
  ])
    assert.equal((await find(q)).status, 400);
  assert.equal((await find('cat', 'limited')).status, 429);
  await assert.rejects(find('cat'), /unavailable/);
  DB.prepare("INSERT INTO collection_sync VALUES(1,?,'','0','','0','',0)").bind(scope).run();
  for (const name of ['Cat', 'Cat_', 'Cat_1', ...Array.from({ length: 60 }, (_, i) => 'cat' + i)])
    DB.prepare(
      "INSERT INTO registered_items(id,name,registered_lt,owner,address) VALUES(lower(hex(randomblob(32))),?,'1','owner','address')",
    )
      .bind(name)
      .run();
  const first = await (await find('CAT')).json();
  assert(first.more);
  assert.equal(first.rows.length, 50);
  assert.equal(first.rows[0].name, 'cat');
  const next = await (await find('cat&after=' + first.rows.at(-1).name)).json();
  assert.equal(new Set([...first.rows, ...next.rows].map(r => r.name)).size, 63);
  assert.deepEqual(
    (await (await find('cat_')).json()).rows.map(r => r.name),
    ['cat_', 'cat_1'],
  );
  await assert.rejects(find('cat', 'client', 'other'), /unavailable/);
});

test('settlement survives eviction, lag, missing registration and competing refunds', async t => {
  const storage = bindings(database(t));
  const attempt = {
    payer: 'wallet',
    controller: 'controller',
    pricing: 'pricing',
    id: 'drawing',
    token: 'aa',
    price: '9007199254740993',
  };
  let evidence = null,
    claim = 0,
    item = false;
  const resolve = (input = attempt) =>
    engine
      .mint_outcome(
        {
          async invoke(op, raw) {
            if (op === 'query') return storage.query(JSON.parse(raw));
            if (op === 'commit') return storage.batch(JSON.parse(raw));
            if (op === 'evidence' && evidence === undefined) throw Error('provider offline');
            return JSON.stringify({ claim, item, evidence }[op]);
          },
        },
        JSON.stringify(input),
        true,
      )
      .then(JSON.parse);
  assert.equal(await resolve(), null);
  evidence = { handle: 'Cat', outcome: null };
  assert.equal((await resolve()).state, 'submitted');
  evidence = null;
  assert.equal((await resolve()).state, 'submitted');
  evidence = { handle: 'Cat', outcome: { state: 'refunded', from: 'controller', token: 'aa', value: attempt.price } };
  claim = 2;
  assert.equal((await resolve()).state, 'submitted');
  evidence = undefined; // The stored receipt now suffices, even after history ages out.
  item = true;
  assert.equal((await resolve()).state, 'drawing');
  assert.equal((await resolve()).state, 'drawing');
  await assert.rejects(resolve({ ...attempt, price: '1' }), /refund amount/);
  await assert.rejects(resolve({ ...attempt, token: 'bb' }), /offline/);
});
