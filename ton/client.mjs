import { beginCell, Dictionary } from '@ton/core';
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
export function collectionData(itemCode, treasury, admin, validator) {
  const versions = Dictionary.empty(Dictionary.Keys.Uint(32), Dictionary.Values.Address());
  versions.set(1,validator);
  const governance = beginCell().storeAddress(admin).storeUint(1,32).storeDict(versions).endCell();
  return beginCell().storeRef(itemCode).storeDict(null).storeAddress(treasury)
    .storeCoins(0n).storeCoins(0n).storeRef(governance).storeUint(0,64).storeDict(null).endCell();
}
export const registerPolicyBody = (version,validator) => beginCell().storeUint(0x504f4c2b,32).storeUint(version,32).storeAddress(validator).endCell();
export const activatePolicyBody = version => beginCell().storeUint(0x504f4c21,32).storeUint(version,32).endCell();
export const reclaimBody = seq => beginCell().storeUint(0x45585021,32).storeUint(seq,64).endCell();
export const mintBody = (art,version) => beginCell().storeUint(0x4d494e54,32).storeUint(version,32).storeRef(art).endCell();
export const retryBody = (id,art) => beginCell().storeUint(0x52545259,32).storeUint(id,256).storeRef(art).endCell();

export function withdrawRevenueBody(amount) {
  return beginCell().storeUint(0x57495448,32).storeCoins(amount).endCell();
}

export function prepareSandboxMint(engine, vms, chunkSize = 127, version = 1) {
  const bytes = engine.compile_vms(vms);
  engine.validate_mint_vma(bytes, mintBudget.bytes, mintBudget.strokes);
  return { bytes, body: mintBody(packVma(bytes,chunkSize),version) };
}
