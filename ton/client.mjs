import { beginCell, Dictionary } from '@ton/core';
import { Buffer } from 'buffer';

// These are sandbox policy, not VMA format limits. packVma is also used by
// tests with nonstandard cell boundaries; IDs are over the original bytes.
export const mintBudget = { bytes: 8192, strokes: 1024, cells: 66 };
// The validator spends the forwarded allowance over multiple batches, and the
// collection returns unused TON. 0.12 TON is only the entrypoint minimum.
export const mintAllowance = byteLength => 120_000_000n + 600_000n * BigInt(byteLength);
export function packVma(bytes, chunkSize = 127) {
  if (!Number.isInteger(chunkSize) || chunkSize < 1 || chunkSize > 127 ||
      bytes.length === 0 || bytes.length > mintBudget.bytes || Math.ceil(bytes.length / chunkSize) > mintBudget.cells) {
    throw new RangeError('outside the testnet mint byte budget');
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

export function collectionData(itemCode, treasury, admin, validator, nameValidator, price = 1000000000n) {
  if (!nameValidator || admin.equals(treasury)) throw Error('Distinct roles and a name validator are required');
  const versions = Dictionary.empty(Dictionary.Keys.Uint(32), Dictionary.Values.Address());
  versions.set(1,validator);
  const names = Dictionary.empty(Dictionary.Keys.Uint(32), Dictionary.Values.Address());
  names.set(1,nameValidator);
  const nominees = beginCell().storeAddress(null).storeAddress(null).endCell();
  const governance = beginCell().storeAddress(admin).storeUint(1,32).storeDict(versions)
    .storeCoins(price).storeUint(1,32).storeDict(names).storeDict(null).storeRef(nominees).endCell();
  return beginCell().storeRef(itemCode).storeDict(null).storeAddress(treasury)
    .storeCoins(0n).storeCoins(0n).storeRef(governance).storeUint(0,64).storeDict(null).endCell();
}
export const registerPolicyBody = (version,validator) => beginCell().storeUint(0x504f4c2b,32).storeUint(version,32).storeAddress(validator).endCell();
export const activatePolicyBody = version => beginCell().storeUint(0x504f4c21,32).storeUint(version,32).endCell();
export const reclaimBody = seq => beginCell().storeUint(0x45585021,32).storeUint(seq,64).endCell();
export const registerNameBody = (v,addr) => beginCell().storeUint(0x4e504c2b,32).storeUint(v,32).storeAddress(addr).endCell();
export const activateNameBody = v => beginCell().storeUint(0x4e504c21,32).storeUint(v,32).endCell();
export const setPriceBody = price => beginCell().storeUint(0x50524345,32).storeCoins(price).endCell();
export const nominateAdminBody = addr => beginCell().storeUint(0x41444d2b,32).storeAddress(addr).endCell();
export const nominateTreasuryBody = addr => beginCell().storeUint(0x5452532b,32).storeAddress(addr).endCell();
export const acceptAdminBody = () => beginCell().storeUint(0x41444d21,32).endCell();
export const acceptTreasuryBody = () => beginCell().storeUint(0x54525321,32).endCell();
export const mintBody = (art,{version,nameVersion,price,handle}) => {
  if (typeof handle !== 'string' || !/^[!-~]{1,64}$/.test(handle)) throw Error('Expected a printable ASCII handle');
  return beginCell().storeUint(0x4e4d4e54,32).storeUint(version,32).storeUint(nameVersion,32)
    .storeCoins(price).storeRef(beginCell().storeBuffer(Buffer.from(handle)).endCell()).storeRef(art).endCell();
};
export const retryBody = (id,art) => beginCell().storeUint(0x52545259,32).storeUint(id,256).storeRef(art).endCell();

export function withdrawRevenueBody(amount) {
  return beginCell().storeUint(0x57495448,32).storeCoins(amount).endCell();
}

export function prepareSandboxMint(engine, vms, quote, chunkSize = 127) {
  const bytes = engine.compile_vms(vms);
  engine.validate_mint_vma(bytes, mintBudget.bytes, mintBudget.strokes);
  return { bytes, body: mintBody(packVma(bytes,chunkSize),quote) };
}
