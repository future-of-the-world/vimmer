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

// TEP-62 gift: attached value pays execution and change returns to the sender.
// No marketplace, sale price, or royalty recipient participates.
export function giftBody(newOwner, responseDestination, queryId = 0n) {
  return beginCell().storeUint(0x5fcc3d14,32).storeUint(queryId,64)
    .storeAddress(newOwner).storeAddress(responseDestination).storeBit(0)
    .storeCoins(0n).storeBit(0).endCell();
}

// Deployment state: the treasury is fixed in the collection StateInit.
export function collectionData(itemCode, treasury) {
  return beginCell().storeRef(itemCode).storeDict(null).storeAddress(treasury)
    .storeCoins(0n).storeCoins(0n).endCell();
}

export function withdrawRevenueBody(amount) {
  return beginCell().storeUint(0x57495448,32).storeCoins(amount).endCell();
}

export function prepareSandboxMint(engine, vms, chunkSize = 127) {
  const bytes = engine.compile_vms(vms);
  engine.validate_mint_vma(bytes, mintBudget.bytes, mintBudget.strokes);
  return { bytes, body: beginCell().storeUint(0x4d494e54, 32).storeRef(packVma(bytes,chunkSize)).endCell() };
}
