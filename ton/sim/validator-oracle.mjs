// The drawing Validator is exercised over actual Check messages so hashing,
// checkpoints and the quote are tested too. Frozen historical contracts use
// explicit fixtures instead (see sandbox.test.mjs).
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { beginCell, contractAddress, toNano } from '@ton/core';
import { code } from '../cli/testnet.mjs';
import { canvasBudget, submission, validatorData, validationAllowance } from '../protocol/drawing-validator.mjs';

export const fingerprint = bytes => BigInt('0x' + createHash('sha256').update(bytes).digest('hex'));

// Test-only independent packing, including for decodable but noncanonical
// samples. A dummy ID would mask a failure to reject redundant geometry.
function candidate(engine, bytes) {
  let decoded;
  try {
    decoded = engine.preview_vma(bytes);
  } catch {
    return 0n;
  }
  const vectors = [],
    rows = [];
  for (let i = 0; i < decoded.length; i += 5) {
    const record = Array.from(decoded.subarray(i, i + 4));
    if (record.some(x => x < 0 || x >= 2 ** 31)) return 0n;
    (record[1] === record[3] ? rows : vectors).push(record);
  }
  // preview_vma already returns (x,y,dx,dy) order.
  const records = vectors.concat(rows.sort((a, b) => a[1] - b[1] || a[0] - b[0]));
  let state = fingerprint('unique');
  for (let i = 0; i < records.length; i += 6) {
    const group = records.slice(i, i + 6);
    const block = beginCell().storeUint(state, 256);
    for (const record of group) for (const n of record) block.storeUint(n, 31);
    for (let j = group.length; j < 6; j++) block.storeUint(0, 124);
    state = fingerprint(block.storeUint(group.length, 8).endCell().beginParse().loadBuffer(126));
  }
  return state;
}

export async function deployDrawingValidator(_chain, admin) {
  const init = { code: await code('mint/validator'), data: validatorData(1, admin.address) };
  const dest = contractAddress(0, init);
  await admin.send({ to: dest, value: toNano('0.2'), init });
  return dest;
}

// Sends one Draft and resolves to the Decision's code (0 when an Issue
// follows) and its optional Issue cell. Every transaction must complete.
export async function checkDrawing(alice, validator, draft, value) {
  const check = beginCell()
    .storeUint(0x43484b21, 32)
    .storeUint(1, 64)
    .storeAddress(alice.address)
    .storeRef(draft)
    .endCell();
  const receipt = await alice.send({ to: validator, value, body: check, bounce: true });
  for (const tx of receipt.transactions) {
    assert(tx, 'Missing transaction');
    assert.equal(tx.description.computePhase.type, 'vm');
    assert.equal(tx.description.computePhase.exitCode, 0);
    assert.equal(tx.description.aborted, false);
  }
  const tx = txAt(receipt, alice.address, 0x44454349);
  assert(tx, 'Missing decision');
  const decision = tx.inMessage.body.beginParse();
  decision.skip(96);
  assert(decision.loadAddress().equals(alice.address));
  return { code: decision.loadUint(32), issue: decision.loadMaybeRef() };
}

const txAt = (receipt, address, op) =>
  receipt.transactions.find(
    t =>
      t.inMessage?.info.dest?.equals(address) &&
      (op === undefined ||
        (t.inMessage.body.bits.length >= 32 && t.inMessage.body.beginParse().preloadUint(32) === op)),
  );

// Compares the Wasm reference with the Validator on one drawing: the Decision
// code, the payer and the issued ID must match the reference's verdict.
// Resolves to the Decision code.
export async function validatorOracle({ chain, snapshot, admin, alice, engine }) {
  await chain.loadFrom(snapshot);
  const validator = await deployDrawingValidator(chain, admin);
  return async (bytes, label, expected) => {
    let work;
    try {
      work = engine.validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes);
    } catch {}
    const ok = Boolean(work);
    if (expected !== undefined) assert.equal(ok, expected, label);
    const id = candidate(engine, bytes);
    if (ok) assert.equal(BigInt('0x' + Buffer.from(engine.drawing_id(bytes)).toString('hex')), id, label);
    else assert.throws(() => engine.drawing_id(bytes), label);
    const draft = submission(bytes, alice.address, { id, handle: 'Check', revision: 1, route: 1 })
      .beginParse()
      .loadRef();
    const { code, issue } = await checkDrawing(
      alice,
      validator,
      draft,
      ok ? validationAllowance(engine.validator_plan, bytes, work) : toNano('5'),
    );
    assert.equal(code === 0, ok, label);
    assert.equal(Boolean(issue), ok);
    if (ok) assert.equal(issue.beginParse().skip(96).loadUintBig(256), id);
    return code;
  };
}
