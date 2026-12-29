import {
  acceptAdminBody,
  acceptOfferBody,
  actionAllowance,
  cancelOfferBody,
  collectionData,
  giftBody,
  nominateAdminBody,
  offerAllowance,
  offerKey,
  placeOfferBody,
  reclaimBody,
  retryAckBody,
  setConfigBody,
  setItemTemplateBody,
  setValidatorBody,
} from '../protocol/client.mjs';
import { mintAllowance, mintBody, packVma } from './historical-mint-fixture.mjs';
import { code } from '../cli/testnet.mjs';
import { submission } from '../protocol/drawing-validator.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { validatorOracle } from './validator-oracle.mjs';
import test, { before } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { internal } from '@ton/sandbox';
import { createChain } from './chain.mjs';
import { beginCell, contractAddress, toNano } from '@ton/core';

const engine = canvasEngine();
const squareV1 = Buffer.from('564d410100000004000004000004040004030004', 'hex');
const n = toNano;
const arg = value => ({ type: 'int', value });
const fingerprint = bytes => BigInt('0x' + createHash('sha256').update(bytes).digest('hex'));
const art = bytes => beginCell().storeBuffer(Buffer.from(bytes)).endCell();
const dot = Buffer.from('564d410100000000', 'hex');
let chain,
  admin,
  alice,
  bob,
  cara,
  treasury,
  validator,
  validatorInit,
  collection,
  collectionInit,
  economics,
  initial,
  itemCode;
const reader = async (target, method, ...args) => (await chain.runGetMethod(target, method, args)).stackReader;
const txAt = (receipt, address, op) =>
  receipt.transactions.find(
    t =>
      t.inMessage?.info.dest?.equals(address) &&
      (op === undefined ||
        (t.inMessage.body.bits.length >= 32 && t.inMessage.body.beginParse().preloadUint(32) === op)),
  );
function exit(tx, expected = 0) {
  assert(tx, 'Missing transaction');
  assert.equal(tx.description.computePhase.type, 'vm');
  assert.equal(tx.description.computePhase.exitCode, expected);
  assert.equal(tx.description.aborted, expected !== 0);
}
function rejected(receipt, expected) {
  const tx = receipt.transactions.find(
    t => t.inMessage?.body.bits.length >= 64 && t.inMessage.body.beginParse().preloadUint(32) === 0x52454a32,
  );
  assert(tx, 'Missing mint rejection: ' + expected);
  assert.equal(tx.inMessage.body.beginParse().skip(32).loadUint(32), expected);
  return tx.inMessage.info.value.coins;
}
const send = (wallet, body, value = '0.5', to = collection) =>
  wallet.send({ to, value: typeof value === 'string' ? n(value) : value, body, bounce: true });
const status = async id => (await reader(collection, 'claim_status', arg(id))).readNumber();
const addressOf = async id => (await reader(collection, 'get_nft_address_by_index', arg(id))).readAddress();
const owner = async item => (await reader(item, 'get_market')).readAddress();
const escrow = async item => {
  const s = await reader(item, 'get_market');
  s.skip(2);
  return s.readBigNumber();
};
const balance = async address => (await chain.getContract(address)).balance;
const rawMint = (art, handle = 'Z', revision = 1n) => mintBody(art, { handle, revision });
const mint = (wallet, bytes = dot, handle = 'Dot', revision = 1n, width = 127) =>
  send(wallet, rawMint(packVma(bytes, width), handle, revision), economics.mintFee + mintAllowance(bytes.length));
const offer = async (
  wallet,
  item,
  {
    price = n('2'),
    nonce = 1n,
    epoch = 0n,
    revision = 1n,
    placementFee = economics.placementFee,
    treasury = economics.treasury,
    saleBps = economics.saleBps,
  } = {},
) => {
  const id = fingerprint(dot),
    key = offerKey(wallet.address, { price, nonce, epoch, saleBps, treasury });
  const receipt = await send(
    wallet,
    placeOfferBody({ id, price, nonce, epoch, revision }),
    price + placementFee + offerAllowance,
  );
  return { key, receipt, itemTx: txAt(receipt, item, 0x46574432) };
};
const resolution = (item, key, accept, wallet) =>
  send(wallet, accept ? acceptOfferBody(key) : cancelOfferBody(key), actionAllowance, item);
const offerStatus = async (item, key) => (await reader(item, 'get_offer', arg(key))).readNumber();
function sent(receipt, from, to, value) {
  return receipt.transactions.some(
    t =>
      t.inMessage?.info.src?.equals(from) && t.inMessage.info.dest.equals(to) && t.inMessage.info.value.coins === value,
  );
}
async function minted() {
  const id = fingerprint(dot);
  await mint(alice);
  assert.equal(await status(id), 2);
  return addressOf(id);
}

before(async () => {
  chain = await createChain();
  chain.now = 1800000000;
  [admin, alice, bob, cara, treasury] = await Promise.all(
    ['admin', 'alice', 'bob', 'cara', 'treasury'].map(name => chain.treasury(name)),
  );
  const [vCode, cCode, iCode] = await Promise.all(['validator-v1', 'collection', 'item'].map(code));
  itemCode = iCode;
  validatorInit = { code: vCode, data: beginCell().storeUint(42, 32).endCell() };
  validator = contractAddress(0, validatorInit);
  economics = { treasury: treasury.address, mintFee: n('0.2'), placementFee: n('0.03'), saleBps: 500 };
  collectionInit = { code: cCode, data: collectionData(itemCode, validator, admin.address, economics) };
  collection = contractAddress(0, collectionInit);
  await admin.send({ to: validator, value: n('0.15'), init: validatorInit });
  await admin.send({ to: collection, value: n('0.4'), init: collectionInit });
  initial = chain.snapshot();
});

test('mint stores exact bytes and display case; either duplicate is rejected; treasury only earns confirmed fees', async () => {
  await chain.loadFrom(initial);
  const bytes = squareV1,
    id = fingerprint(bytes),
    handle = 'Ab_' + '9'.repeat(61);
  const first = await mint(alice, bytes, handle, 1n, 3);
  assert.equal(await status(id), 2);
  const address = await addressOf(id);
  assert(sent(first, collection, treasury.address, economics.mintFee));
  const data = await reader(address, 'get_nft_data');
  assert.equal(data.readNumber(), -1);
  assert.equal(data.readBigNumber(), id);
  assert(data.readAddress().equals(collection));
  assert(data.readAddress().equals(alice.address));
  assert(data.readCell().equals(packVma(bytes, 3)));
  const name = (await reader(address, 'get_drawing_name')).readCell().beginParse();
  assert.equal(name.loadStringTail(), handle);
  const resolved = await reader(collection, 'resolve_handle', {
    type: 'cell',
    cell: art(Buffer.from(handle.toLowerCase())),
  });
  assert.equal(resolved.readBigNumber(), id);
  assert.equal(rejected(await mint(bob, bytes, 'Other'), 411), economics.mintFee);
  exit(txAt(await mint(bob, dot, handle.toLowerCase()), collection), 411);
  const malformedName = beginCell()
    .storeUint(0x4d4e5432, 32)
    .storeUint(1, 64)
    .storeRef(art(Buffer.from('Hi!')))
    .storeRef(art(dot))
    .endCell();
  exit(txAt(await send(bob, malformedName), collection), 418);
  assert.throws(() => rawMint(art(dot), 'a\n'));
  assert.equal(await status(fingerprint(dot)), 0);
});

test('bounced initialization unlocks both identities and returns the original fee', async () => {
  await chain.loadFrom(initial);
  // A validator has no Initialize handler, so it cannot acknowledge this deployment.
  exit(txAt(await send(admin, setItemTemplateBody(validatorInit.code)), collection));
  const failed = await mint(alice, dot, 'Dot', 2n);
  assert.equal(rejected(failed, 415), economics.mintFee);
  assert.equal(await status(fingerprint(dot)), 0);
  assert.equal(
    (await reader(collection, 'resolve_handle', { type: 'cell', cell: art(Buffer.from('Dot')) })).readBigNumber(),
    -1n,
  );
  assert(!sent(failed, collection, treasury.address, economics.mintFee));
  await send(admin, setItemTemplateBody(itemCode));
  assert(sent(await mint(bob, dot, 'DOT', 3n), collection, treasury.address, economics.mintFee));
});

test('an initialized item can acknowledge again without deploying afresh or paying twice', async () => {
  await chain.loadFrom(initial);
  const id = fingerprint(dot);
  const stream = await chain.sendMessageIter(
    internal({ from: alice.address, to: collection, value: n('0.7'), body: rawMint(art(dot)) }),
    { allowParallel: true },
  );
  // Stop before delivery of the original ack.
  for await (const tx of stream) {
    exit(tx);
    if (
      tx.outMessages.values().some(m => m.body.bits.length >= 32 && m.body.beginParse().preloadUint(32) === 0x41434b21)
    )
      break;
  }
  assert.equal(await status(id), 1);
  const item = await addressOf(id);
  const money = await balance(treasury.address);
  assert.equal((await reader(item, 'get_nft_data')).readBigNumber(), -1n);
  exit(txAt(await send(bob, retryAckBody(id)), collection), 413);
  const retry = await send(alice, retryAckBody(id));
  assert(sent(retry, collection, treasury.address, economics.mintFee));
  assert((await balance(treasury.address)) > money);
  assert.equal(await status(id), 2);
  assert((await addressOf(id)).equals(item));
  exit(txAt(await send(alice, retryAckBody(id)), collection), 413);
});

test('a late validator response after a mint timeout cannot resurrect its claim or spend another mint fee', async () => {
  await chain.loadFrom(initial);
  const msg = internal({ from: alice.address, to: collection, value: n('0.7'), body: rawMint(art(dot)) });
  const pending = await chain.sendMessageIter(msg, { allowParallel: true });
  exit((await pending.next()).value);
  chain.now += 3601;
  assert.equal(rejected(await send(alice, reclaimBody(1n)), 417), economics.mintFee);
  let processed = 0;
  for await (const tx of pending) {
    exit(tx);
    processed++;
  }
  assert(processed >= 2);
  assert.equal(await status(fingerprint(dot)), 0);
});

test('only admin can rotate the validator; in-flight requests authenticate their original validator', async () => {
  await chain.loadFrom(initial);
  const nextInit = { ...validatorInit, data: beginCell().storeUint(43, 32).endCell() };
  const next = contractAddress(0, nextInit);
  await admin.send({ to: next, value: n('0.15'), init: nextInit });
  const active = async () => (await reader(collection, 'get_validator')).readAddress();
  const assigned = async seq => {
    const s = await reader(collection, 'get_mint_request', arg(seq));
    s.skip(3);
    return s.readAddress();
  };
  async function queue(wallet, bytes, handle, expected) {
    const msg = internal({ from: wallet.address, to: collection, value: n('0.7'), body: rawMint(art(bytes), handle) });
    const stream = await chain.sendMessageIter(msg, { allowParallel: true });
    const { value } = await stream.next();
    exit(value);
    const check = value.outMessages.values().find(m => m.info.type === 'internal' && m.info.dest.equals(expected));
    assert.equal(check?.body.beginParse().preloadUint(32), 0x43484b21);
    return stream;
  }
  async function rejectWrongValidator(from, payer, seq, bytes) {
    const verdict = beginCell()
      .storeUint(0x444f4e45, 32)
      .storeUint(seq, 64)
      .storeAddress(payer.address)
      .storeUint(fingerprint(bytes), 256)
      .storeUint(0, 32)
      .endCell();
    const tx = await chain.sendMessage(internal({ from, to: collection, value: n('0.25'), body: verdict }));
    exit(txAt(tx, collection), 413);
    assert.equal(await status(fingerprint(bytes)), 0);
  }

  assert((await active()).equals(validator));
  const old = await queue(alice, dot, 'Old', validator);
  exit(txAt(await send(bob, setValidatorBody(next)), collection), 413);
  exit(txAt(await send(admin, setValidatorBody(collection)), collection), 416);
  assert((await active()).equals(validator));
  exit(txAt(await send(admin, setValidatorBody(next)), collection));
  assert((await active()).equals(next));
  assert((await assigned(1n)).equals(validator));
  const bytes = squareV1;
  const current = await queue(bob, bytes, 'New', next);
  assert((await assigned(2n)).equals(next));
  await rejectWrongValidator(next, alice, 1n, dot);
  await rejectWrongValidator(validator, bob, 2n, bytes);

  exit(txAt(await send(admin, setValidatorBody(validator)), collection));
  assert((await active()).equals(validator));
  for await (const tx of current) exit(tx);
  for await (const tx of old) exit(tx);
  assert.equal(await status(fingerprint(dot)), 2);
  assert.equal(await status(fingerprint(bytes)), 2);
  const afterRollback = await mint(cara, strokeBytes([[0, 0, 2, 0]]), 'Rollback');
  exit(txAt(afterRollback, validator, 0x43484b21));
});

test('a Check bounced by the original validator still refunds after rotation', async () => {
  await chain.loadFrom(initial);
  const missing = contractAddress(0, { ...validatorInit, data: beginCell().storeUint(44, 32).endCell() });
  exit(txAt(await send(admin, setValidatorBody(missing)), collection));
  const msg = internal({ from: alice.address, to: collection, value: n('0.7'), body: rawMint(art(dot)) });
  const stream = await chain.sendMessageIter(msg, { allowParallel: true });
  exit((await stream.next()).value);
  exit(txAt(await send(admin, setValidatorBody(validator)), collection));
  const transactions = [];
  for await (const tx of stream) transactions.push(tx);
  assert.equal(rejected({ transactions }, 415), economics.mintFee);
  assert.equal(await status(fingerprint(dot)), 0);
  assert(!sent({ transactions }, collection, treasury.address, economics.mintFee));
  await mint(alice);
  assert.equal(await status(fingerprint(dot)), 2);
});

test('offers have no deadline; only the owner can accept and fees/treasury are locked at placement', async () => {
  await chain.loadFrom(initial);
  const item = await minted();
  const { key, receipt, itemTx } = await offer(bob, item);
  exit(itemTx);
  assert.equal(await offerStatus(item, key), 1);
  assert.equal(await escrow(item), n('2'));
  assert(sent(receipt, item, treasury.address, economics.placementFee));
  exit(txAt(await resolution(item, key, true, cara), item), 413);
  exit(txAt(await resolution(item, key, false, alice), item), 413);
  const next = { ...economics, treasury: cara.address, saleBps: 1000, offersPaused: true, mintPaused: true };
  exit(txAt(await send(bob, setConfigBody(next)), collection), 413);
  exit(txAt(await send(admin, setConfigBody(next)), collection));
  exit(txAt((await offer(cara, item, { revision: 2n })).receipt, collection), 416);
  exit(txAt(await mint(bob, dot, 'two', 2n), collection), 416);
  chain.now += 60 * 60 * 24 * 365;
  const accepted = await resolution(item, key, true, alice);
  exit(txAt(accepted, item));
  assert(sent(accepted, item, alice.address, n('1.9')));
  assert(sent(accepted, item, treasury.address, n('0.1')));
  assert((await owner(item)).equals(bob.address));
  assert.equal(await escrow(item), 0n);
  assert.equal(await offerStatus(item, key), 0);
  exit(txAt(await resolution(item, key, false, bob), item), 417);
});

test('gift and sale invalidate old offers; only the original bidder can recover the escrow', async () => {
  await chain.loadFrom(initial);
  const item = await minted();
  const [bid, other] = [await offer(bob, item), await offer(cara, item, { price: n('3') })];
  assert.equal(await escrow(item), n('5'));
  exit(txAt(await resolution(item, bid.key, true, alice), item));
  exit(txAt(await resolution(item, other.key, true, bob), item), 413);
  const old = await offer(alice, item, { nonce: 7n, epoch: 1n });
  exit(old.itemTx);
  exit(txAt(await send(bob, giftBody(cara.address, bob.address), actionAllowance, item), item));
  exit(txAt(await resolution(item, old.key, true, cara), item), 413);
  for (const [wallet, key, price] of [
    [alice, old.key, '2'],
    [cara, other.key, '3'],
  ]) {
    const refund = await resolution(item, key, false, wallet);
    exit(txAt(refund, item));
    assert(sent(refund, item, wallet.address, n(price)));
  }
  assert.equal(await escrow(item), 0n);
});

test('failed relay refunds bidder and does not charge placement; canceled nonce cannot substitute different sale terms', async () => {
  await chain.loadFrom(initial);
  const item = await minted();
  const oldBalance = await balance(treasury.address);
  for (const [wallet, params] of [
    [alice, {}],
    [bob, { epoch: 1n }],
  ]) {
    const r = await offer(wallet, item, params);
    exit(r.itemTx, 416);
    const refund = r.receipt.transactions.find(
      t =>
        t.inMessage?.info.src?.equals(collection) &&
        t.inMessage.info.dest.equals(wallet.address) &&
        !t.inMessage.info.bounced,
    );
    assert(refund?.inMessage.info.value.coins >= n('2'));
  }
  assert.equal(await balance(treasury.address), oldBalance);
  const first = await offer(bob, item);
  exit(txAt(await resolution(item, first.key, false, bob), item));
  const newer = await offer(bob, item, { price: n('0.5') });
  exit(newer.itemTx);
  assert.notEqual(first.key, newer.key);
  exit(txAt(await resolution(item, first.key, true, alice), item), 417);
  assert.equal(await escrow(item), n('0.5'));
});

test('two-step admin rotation; stale fee revision is rejected', async () => {
  await chain.loadFrom(initial);
  exit(txAt(await send(admin, nominateAdminBody(cara.address)), collection));
  exit(txAt(await send(bob, acceptAdminBody()), collection), 413);
  exit(txAt(await send(cara, acceptAdminBody()), collection));
  exit(txAt(await send(admin, setConfigBody(economics)), collection), 413);
  exit(txAt(await send(cara, setConfigBody({ ...economics, mintFee: 0n })), collection));
  exit(txAt(await mint(bob), collection), 416);
  await send(bob, rawMint(art(dot), '7', 2n));
  assert.equal(await status(fingerprint(dot)), 2);
});

// Identical start positions and varint widths in all three fixtures.
const header = [0x56, 0x4d, 0x41, 1];
function boundaryScratch(kind, wide = false) {
  const dx = i => (kind === 'lines' || (kind === 'mixed' && i % 2 === 0) ? 2 : 0);
  const bytes = [...header, 0, 0, dx(0), 0];
  for (let i = 1; i < 1024; i++) {
    bytes.push(128, 128, 2, ...(wide && i === 1 ? [128, 128, 128, 2] : [128, 128, 2]), dx(i), 0);
  }
  return Uint8Array.from(bytes);
}

function strokeBytes(strokes) {
  const bytes = [...header];
  let px = 0,
    py = 0;
  for (const [x, y, dx, dy] of strokes) {
    for (const value of [x - px, y - py, dx, dy]) {
      let zig = value < 0 ? -2 * value - 1 : 2 * value;
      while (zig >= 128) {
        bytes.push(128 + (zig % 128));
        zig = Math.floor(zig / 128);
      }
      bytes.push(zig);
    }
    [px, py] = [x, y];
  }
  return Uint8Array.from(bytes);
}

test('mint packed vectors, coverage, row predictors and logical work match Canvas', async () => {
  const compare = await validatorOracle({ chain, snapshot: initial, admin, alice, engine });
  const packed = hex => Buffer.from('564d4101' + hex, 'hex');
  for (const tail of [
    'e0',
    'fe1d002010c0', // dot and two touching, non-collinear diagonals
    'fe100017c3000000009bfffffffd', // full coordinate range
    'fe201fffe00000000000000003fffffff7ffffffe80000000fffffffffffffffffffffff3fffffff8000000000000001fffffffa',
    'fe120000831dc0e4ff0210', // shared start, nearby uncovered dot
    'fe0a010042f0e0', // dot before the first arbitrary direction
    'fe400008435b63be80', // directions may recur at a new start after a vertical
    'fe200018430a6e18', // separated verticals with a different slope between them
    'fe320008842656aed0ff0010', // shared starts, sparse dot outside every interval
    'e0b000bf0000ff0011', // extended gap, length and skipped row
  ])
    await compare(packed(tail), tail, true);
  for (const tail of [
    '',
    '0000000000',
    '01',
    '02e0',
    'fe0d00',
    'fe0d0060',
    'fe050000',
    'fe0f0000',
    'fe0d0000e0',
    'fe08000081a1',
    'fe080000a150',
    'fe0800003f00',
    'feffffffff0f000000',
    'fe0d0000fe0d0000',
    'c000',
    'ff010200',
    'ff800000',
    'ffffffffff10',
    'fe1d002010a0', // touching collinear
    'fe0a000083b8ff0210', // dot covered by a slope
    'fe200000835b6e', // same start and slope, interrupted by another direction
    'fe2000104315bcc0', // touching verticals with a different slope between them
    'fe120008432ec0ff0400', // sparse dot on a vertical endpoint
    'fe300008842656aeb0', // collinear pair in the second group of starts
    'fe100110841de4c0ff0001', // collinear overlap
  ])
    await compare(packed(tail), tail, false);
  await compare(dot, 'obsolete stroke layout', false);
  await compare(Buffer.from('564d41e0', 'hex'), 'missing version', false);
  await compare(Buffer.from('564d4102e0', 'hex'), 'unsupported version', false);
  // Four or five slopes followed by 128 dots. Five directions pass only
  // when larger logical offsets pay for the extra work.
  for (const [prefix, gap, valid] of [
    ['fe3a0310841c3796f4ded0', '10', true],
    ['fe4a0310851c1bc5bc9bcdbd10', '10', false],
    ['fe4a0310851c1bc5bc9bcdbd10', 'b0a4ea01', true],
  ])
    await compare(packed(prefix + 'dfc90700' + gap.repeat(127)), gap, valid);
  // Exactly 125 probes. The signed +64 step from the previous start
  // occupies two groups, unlike +63 (or -64 with the edge reversed).
  for (const [step, ok] of [
    ['87', false],
    ['89', true],
  ]) {
    await compare(packed('fe4a0310851c1bc5bc9bcdbd10df' + step + '0100' + '10'.repeat(24)), step, ok);
  }
  // 200 vectors from (0,0) to (1,i+2), each a one-bit X and nine-bit Y.
  let bits = '';
  for (let i = 0; i < 200; i++) bits += (512 + 2 * (i + 2) - 1).toString(2);
  const slopes = Buffer.from(bits.match(/.{8}/g).map(b => parseInt(b, 2)));
  for (const [tail, ok] of [
    ['f8e0', true],
    ['f8' + 'e0'.repeat(9), false],
    ['ff900310', false],
  ]) {
    await compare(Buffer.concat([packed('fef218000049'), slopes, Buffer.from(tail, 'hex')]), tail, ok);
  }
  await compare(engine.compile_vms('kl'.repeat(4096)), '8192 strokes', true);
  // A full staircase is valid Canvas geometry but too large for one wallet message.
  const staircase = engine.compile_vms('kl'.repeat(16384));
  engine.validate_draft_vma(staircase);
  assert.throws(() => submission(staircase, alice.address, { id: 1n, handle: 'Check', revision: 1, route: 1 }), {
    mintCode: 'MESSAGE_TOO_LARGE',
  });
  // Packed verticals isolate the stroke boundary from the wallet byte limit.
  await compare(packed('fef9ff1f0200002a' + 'aa'.repeat(8191)), '32768 strokes', true);
  await compare(packed('fe8980200200002a' + 'aa'.repeat(8191) + '80'), '32769 strokes', false);
});

test('max-size mint fits the reviewed budget at 8192 bytes, 66 cells and 1024 records', async () => {
  await chain.loadFrom(initial);
  for (const [bytes, width] of [
    [boundaryScratch('dots', true), 127],
    [boundaryScratch('dots'), 124],
  ]) {
    let chain;
    for (let i = (Math.ceil(bytes.length / width) - 1) * width; i >= 0; i -= width) {
      const chunk = beginCell().storeBuffer(Buffer.from(bytes.subarray(i, i + width)));
      if (chain) chunk.storeRef(chain);
      chain = chunk.endCell();
    }
    const result = await send(alice, rawMint(chain), n('1'));
    exit(txAt(result, collection), 410);
    assert(!txAt(result, validator), 'oversized input was not queued');
  }
  for (const kind of ['dots', 'lines', 'mixed']) {
    await chain.loadFrom(initial);
    const bytes = boundaryScratch(kind);
    assert.equal(bytes.length, 8192);
    const result = await mint(alice, bytes, 'Limit', 1n, 125);
    assert.equal(await status(fingerprint(bytes)), 2, kind);
    assert(sent(result, collection, treasury.address, economics.mintFee));
  }
});

test('off-axis mint checkpoints cover dots and enforce the byte-scaled work limit', async () => {
  await chain.loadFrom(initial);
  const lines = Array.from({ length: 1000 }, (_, i) => [0, 0, 1, i + 2]);
  const dots = Array.from({ length: 6 }, (_, i) => [2, i, 0, 0]);
  const bytes = strokeBytes([...lines, ...dots.slice(0, 4)]);
  const result = await mint(alice, bytes, 'ManySlopes');
  assert.equal(await status(fingerprint(bytes)), 2);
  assert(sent(result, collection, treasury.address, economics.mintFee));

  const tooMuchWork = strokeBytes([...lines, ...dots]);
  rejected(await mint(bob, tooMuchWork, 'TooMuchWork'), 410);

  // The dot lies on the last slope, so the scan must remember it across a batch.
  const covered = strokeBytes([...lines, [1, 1001, 0, 0]]);
  rejected(await mint(bob, covered, 'Covered'), 410);
});

test('seeded differential fuzz: WASM reference vs TVM, packed records and mutations', async t => {
  const seed = 0x564d41;
  let state = seed,
    accepted = 0,
    rejected = 0;
  function random(n) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return (state >>> 0) % n;
  }
  const oracle = await validatorOracle({ chain, snapshot: initial, admin, alice, engine });
  async function compare(bytes, label) {
    if ((await oracle(bytes, `seed=${seed} case=${label}`)) === 0) accepted++;
    else rejected++;
  }
  const ops = ['h', 'j', 'k', 'l', 'f;kl;', ';jl;', ';hj;', ';kh;', "'gfljg", 'agkljhg', 'ddddddddddddddl'];
  for (let i = 0; i < 128; i++) {
    const source = Array.from({ length: 4 + random(48) }, () => ops[random(ops.length)]).join('');
    const bytes = engine.compile_vms(source);
    await compare(bytes, `${i}/original`);
    let mut = Array.from(bytes);
    const at = 4 + random(mut.length - 4);
    switch (i % 6) {
      case 0:
        mut.splice(at, 0, 128, 0);
        break;
      case 1:
        mut[at] ^= 1 << random(8);
        break;
      case 2:
        mut = mut.slice(0, at);
        break;
      case 3:
        mut.push(0, 0, 0, 0);
        break;
      case 4:
        mut.splice(at, 1);
        break;
      case 5:
        mut.push(...mut.slice(4));
        break;
    }
    await compare(Uint8Array.from(mut), `${i}/mutation`);
  }
  await compare(engine.compile_vms('kl'.repeat(512)), '1024 records');
  await compare(engine.compile_vms('kl'.repeat(512) + 'k'), '1025 records');
  assert(accepted >= 130 && rejected > 64);
  t.diagnostic(`seed 0x${seed.toString(16)}: ${accepted} accepted, ${rejected} rejected, no disagreements`);
});

test('frozen historical TVM getter accepts canonical fixtures and rejects malformed records', async t => {
  await chain.loadFrom(initial);
  let maxGas = 0n;
  const check = async (bytes, valid) => {
    const get = chain.runGetMethod(validator, 'scratch_id', [{ type: 'cell', cell: packVma(bytes) }]);
    if (valid) {
      const result = await get;
      assert.equal(result.stackReader.readBigNumber(), fingerprint(bytes));
      maxGas = result.gasUsed > maxGas ? result.gasUsed : maxGas;
    } else {
      await assert.rejects(get, e => e.exitCode === 410);
    }
  };
  await check(dot, true);
  await check(squareV1, true);
  // Feed the deployed getter the same geometry in its original test framing.
  for (const source of ["'glhg", 'f;jl;', 'ag;kl;g', "l'lf;kl;f;hj;", 'kl'.repeat(8), 'kl'.repeat(9)]) {
    const trace = engine.preview_vma(engine.compile_vms(source));
    const strokes = [];
    for (let i = 0; i < trace.length; i += 5) {
      const [x, y, u, v] = trace.subarray(i, i + 4);
      strokes.push([x, y, u - x, v - y]);
    }
    await check(strokeBytes(strokes), true);
  }
  await check(strokeBytes(Array.from({ length: 1025 }, (_, i) => [i * 2, 0, 0, 0])), false);
  const fragmented = await chain.runGetMethod(validator, 'scratch_id', [{ type: 'cell', cell: packVma(squareV1, 1) }]);
  assert.equal(fragmented.stackReader.readBigNumber(), fingerprint(squareV1));
  for (const tail of [[], [0, 0], [0, 0, 0], [0, 0, 128, 0, 0], [0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]]) {
    await check(Uint8Array.from([...header, ...tail]), false);
  }
  for (const strokes of [
    [[1, 0, 1, 0]], // unanchored
    [[0, 0, -1, 0]], // backwards
    [
      [0, 0, 1, 0],
      [1, 0, 1, 0],
    ], // touching
    [
      [0, 0, 0, 0],
      [0, 0, 1, 0],
    ], // dot at the start
    [
      [0, 0, 1, 0],
      [1, 0, 0, 0],
    ], // dot at the end
    [
      [0, 0, 3, 6],
      [0, 1, 1, 0],
      [1, 2, 1, 2],
    ], // nonadjacent, same supporting line
    [
      [0, 0, 2, 4],
      [1, 2, 0, 0],
    ], // dot on an arbitrary slope
    [
      [0, 4, 2, -4],
      [2, 0, 0, 0],
    ], // dot on a falling stroke
    [
      [0, 0, 2147483647, 0],
      [2147483647, 0, 1, 0],
    ], // out-of-range endpoint
  ])
    await check(strokeBytes(strokes), false);
  for (const strokes of [
    [[0, 2, 1, -2]], // the proposed half-left, full-up stroke, sorted by start
    [
      [0, 0, 2, 4],
      [1, 3, 0, 0],
    ], // nearby but uncovered dot
    [
      [0, 0, 2, 4],
      [0, 4, 2, -4],
    ], // crossing strokes, not collinear
    [
      [0, 0, 0, 2],
      [0, 0, 2, 0],
      [0, 0, 2, 4],
    ], // shared start, signed delta ordering
    [[0, 2147483647, 2147483647, -2147483647]], // full anchored range
  ])
    await check(strokeBytes(strokes), true);
  const square = art(squareV1);
  const exotic = beginCell().storeUint(2, 8).storeUint(0, 256).endCell({ exotic: true });
  for (const malformed of [
    exotic,
    beginCell().storeSlice(square.beginParse()).storeBit(0).endCell(),
    beginCell().storeSlice(square.beginParse()).storeRef(square).endCell(),
  ]) {
    rejected(await send(bob, rawMint(malformed)), 410);
  }
  t.diagnostic(`highest validation getter cost in small corpus: ${maxGas} gas`);
});
