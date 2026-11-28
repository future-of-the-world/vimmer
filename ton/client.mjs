import { beginCell } from '@ton/core';
import { Buffer } from 'buffer';

// These are sandbox policy, not VMA format limits. packVma is also used by
// tests with nonstandard cell boundaries; IDs are over the original bytes.
export const mintBudget = { bytes: 8192, strokes: 1024, cells: 66 };
export function packVma(bytes, chunkSize = 127) {
  if (!Number.isInteger(chunkSize) || chunkSize < 1 || chunkSize > 127 ||
      bytes.length === 0 || bytes.length > mintBudget.bytes || Math.ceil(bytes.length / chunkSize) > mintBudget.cells) {
    throw new RangeError('outside sandbox payload budget');
  }
  let next;
  for (let i = Math.floor((bytes.length - 1) / chunkSize) * chunkSize; i >= 0; i -= chunkSize) {
    const chunk = beginCell().storeBuffer(Buffer.from(bytes.subarray(i,i+chunkSize)));
    if (next) chunk.storeRef(next);
    next = chunk.endCell();
  }
  return next;
}

export function prepareSandboxMint(engine, vms, chunkSize = 127) {
  const bytes = engine.compile_vms(vms);
  engine.validate_mint_vma(bytes, mintBudget.bytes, mintBudget.strokes);
  return { bytes, body: beginCell().storeUint(0x4d494e54, 32).storeRef(packVma(bytes,chunkSize)).endCell() };
}
