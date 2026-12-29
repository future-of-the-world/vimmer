import { beginCell } from '@ton/core';
import { Buffer } from 'buffer';
import { nameRule, validName } from './client.mjs';
import { acceptQuote } from './mint-pricing.mjs';

export const canvasBudget = { bytes: 256 * 1024, strokes: 32768 };
// Reserve 512 bytes (more than twice the tested active V4R2/W5 overhead)
// out of the 65,535-byte external message for the wallet envelope.
// Size the complete indexed mint BOC (including name, routing and CRC), not
// the source or its base64 representation. No signing or wallet access here.
export const maxMintBoc = 65_535 - 512;
export function validatorData(release, admin, pool = 250_000_000n) {
  if (admin?.workChain !== 0) throw Error('Expected basechain Validator admin');
  // Worker seeds and rent are earmarked inside the primary balance.
  return beginCell()
    .storeUint(release, 32)
    .storeUint(0, 64)
    .storeUint(0, 8)
    .storeUint(0, 16)
    .storeDict(null)
    .storeAddress(admin)
    .storeUint(0, 8)
    .storeUint(0, 8)
    .storeCoins(pool)
    .storeDict(null)
    .storeAddress(null)
    .endCell();
}
export const expireScan = job => beginCell().storeUint(0x45585052, 32).storeUint(job, 64).endCell();

// Physical cells are shared, but every logical leaf needs a dictionary
// entry. Include exactly the same ticket overhead as Validator admission.
const jobOverhead = 12 + 1; // ticket and one geometry checkpoint
function framingCells(mint) {
  const seen = new Set();
  let leaves = 0;
  function walk(cell, branch) {
    seen.add(cell.hash().toString('hex'));
    if (branch && cell.bits.length) leaves++;
    for (const ref of cell.refs) walk(ref, branch && !cell.bits.length);
  }
  walk(mint.refs[0].refs[1].refs[0], true);
  return seen.size + 2 * leaves + jobOverhead;
}

export function validationCells(calculate, bytes, work, mint, compact = true) {
  return Number(calculate(bytes, work, compact)[0]) + framingCells(mint);
}

export function validationAllowance(calculate, bytes, work, mint, compact = true, strokes = canvasBudget.strokes) {
  const [reservation, allowance] = calculate(bytes, work, compact);
  const cells = Number(reservation);
  // Only count framing when the worst-case tree could cross the limit.
  if (
    work[0] + work[1] > strokes ||
    (mint && cells + 2560 + 128 + jobOverhead > 60000 && cells + framingCells(mint) > 60000)
  ) {
    throw Object.assign(Error('Drawing exceeds Validator capacity'), { mintCode: 'VALIDATOR_CAPACITY' });
  }
  return allowance;
}

export function snake(bytes) {
  let tail;
  for (let at = Math.floor((bytes.length - 1) / 127) * 127; at >= 0; at -= 127) {
    const cell = beginCell().storeBuffer(bytes.subarray(at, at + 127));
    if (tail) cell.storeRef(tail);
    tail = cell.endCell();
  }
  return tail;
}

// Branches have no bits, just ordered references. Each leaf is a short
// byte snake. TON BOC serialization shares identical cells and subtrees.
export function contentTree(bytes, width = 4064) {
  if (
    !bytes.length ||
    !Number.isInteger(width) ||
    width < 127 ||
    width > 128 * 127 ||
    width % 127 ||
    bytes.length > 64 * width
  )
    throw Error('Invalid byte tree dimensions');
  let nodes = [];
  for (let i = 0; i < bytes.length; i += width) nodes.push(snake(bytes.subarray(i, i + width)));
  while (nodes.length > 1) {
    const parents = [];
    for (let i = 0; i < nodes.length; i += 4) {
      const branch = beginCell();
      for (const child of nodes.slice(i, i + 4)) branch.storeRef(child);
      parents.push(branch.endCell());
    }
    nodes = parents;
  }
  return nodes[0];
}

export function readContentTree(root) {
  // Traverse logical occurrences, including shared subtrees, within the
  // same limits as submission. Never expand an arbitrary wallet DAG.
  const chunks = [];
  let size = 0,
    visits = 0;
  function collect(cell, depth) {
    if (++visits > 8300 || depth > 132 || cell.isExotic || cell.bits.length % 8) throw Error('Invalid content tree');
    if (cell.bits.length) {
      size += cell.bits.length / 8;
      if (size > canvasBudget.bytes) throw Error('Oversized drawing');
      chunks.push(cell.beginParse().loadBuffer(cell.bits.length / 8));
    }
    for (const child of cell.refs) collect(child, depth + 1);
  }
  collect(root, 0);
  return Buffer.concat(chunks);
}

// The ID comes from verified geometry. This layer only packs the wire message.
export function submission(bytes, controller, { id, handle, route, revision, token, template }) {
  if (!validName(handle)) throw Error(nameRule);
  if (!bytes.length || bytes.length > canvasBudget.bytes) throw Error('Outside the Canvas byte budget');
  const data = Buffer.from(bytes);
  if (typeof id !== 'bigint') throw Error('Missing drawing identity');
  const name = beginCell().storeStringTail(handle).endCell();
  let best,
    size = maxMintBoc + 1;
  for (const width of [1016, 2032, 4064, 8128, 16256]) {
    if (data.length > 64 * width) continue;
    const tree = contentTree(data, width);
    const art = beginCell().storeUint(id, 256).storeRef(tree).endCell();
    const payload = beginCell();
    if (template !== undefined) payload.storeUint(template, 256);
    const draft = payload.storeRef(name).storeRef(art).endCell();
    const mint = acceptQuote(controller, route, revision, draft, token);
    const length = mint.toBoc({ idx: true }).length;
    if (length < size) {
      size = length;
      best = mint;
    }
    if (data.length <= width) break; // wider leaves would produce the same snake
  }
  if (!best) throw Object.assign(Error('Drawing does not fit one wallet message'), { mintCode: 'MESSAGE_TOO_LARGE' });
  return best;
}
