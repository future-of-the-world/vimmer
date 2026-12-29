// Only for sandbox tests of the immutable deployment. Never bundled in mint clients.
import { beginCell } from '@ton/core';
import { nameRule, validName } from '../protocol/client.mjs';
import { Buffer } from 'buffer';

// These are sandbox policy, not VMA format limits. packVma is also used by
// tests with nonstandard cell boundaries; IDs are over the original bytes.
const mintBudget = { bytes: 8192, strokes: 1024, cells: 66 };
// The validator spends the forwarded allowance over multiple batches, and the
// collection returns unused TON. 0.20 TON is only the entrypoint minimum.
export const mintAllowance = byteLength => 200_000_000n + 600_000n * BigInt(byteLength);
export function packVma(bytes, chunkSize = 127) {
  if (
    !Number.isInteger(chunkSize) ||
    chunkSize < 1 ||
    chunkSize > 127 ||
    bytes.length === 0 ||
    bytes.length > mintBudget.bytes ||
    Math.ceil(bytes.length / chunkSize) > mintBudget.cells
  ) {
    throw new RangeError('outside the mint byte budget');
  }
  let next;
  for (let i = Math.floor((bytes.length - 1) / chunkSize) * chunkSize; i >= 0; i -= chunkSize) {
    const chunk = beginCell().storeBuffer(Buffer.from(bytes.subarray(i, i + chunkSize)));
    if (next) chunk.storeRef(next);
    next = chunk.endCell();
  }
  return next;
}

export const mintBody = (art, { revision, handle }) => {
  if (!validName(handle)) throw Error(nameRule);
  return beginCell()
    .storeUint(0x4d4e5432, 32)
    .storeUint(revision, 64)
    .storeRef(beginCell().storeStringTail(handle).endCell())
    .storeRef(art)
    .endCell();
};
