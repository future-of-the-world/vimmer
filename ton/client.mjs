import { beginCell } from '@ton/core';
import { Buffer } from 'buffer';

// These are sandbox policy, not VMA format limits. packVma is also used by
// tests with nonstandard cell boundaries; IDs are over the original bytes.
export const mintBudget = { bytes: 8192, strokes: 1024, cells: 66 };
// The validator spends the forwarded allowance over multiple batches, and the
// collection returns unused TON. 0.20 TON is only the entrypoint minimum.
export const mintAllowance = byteLength => 200_000_000n + 600_000n * BigInt(byteLength);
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

export const protocolVersion = 2n;
export const offerAllowance = 120_000_000n;
export const offerStorage = 20_000_000n;
export const actionAllowance = 50_000_000n;
export const validName = name => typeof name === 'string' && name.length >= 1 && name.length <= 64 && !/[^A-Za-z0-9_]/.test(name);
export const nameRule = 'Use 1–64 ASCII letters, digits or underscores. Names are case-insensitive.';

const op = code => beginCell().storeUint(code,32);
function checkEconomics(treasury,saleBps) {
  if (treasury.workChain !== 0) throw Error('Use a basechain treasury wallet');
  if (BigInt(saleBps) < 0n || BigInt(saleBps) > 10_000n) throw Error('Expected sale fee in basis points (0–10000)');
}

export function collectionData(itemCode, validator, admin, economics) {
  // Config storage places the treasury before the revision; the admin message does not.
  const { treasury, mintFee, placementFee, saleBps, mintPaused = false, offersPaused = false } = economics;
  if (admin.workChain !== 0) throw Error('Use a basechain admin wallet');
  checkEconomics(treasury,saleBps);
  const config = beginCell().storeAddress(admin).storeAddress(treasury).storeUint(1,64);
  config.storeCoins(mintFee).storeCoins(placementFee).storeUint(saleBps,16)
    .storeBit(mintPaused).storeBit(offersPaused).storeMaybeRef(null);
  const pending = beginCell().storeDict(null).storeDict(null).endCell();
  return beginCell().storeAddress(validator).storeRef(itemCode).storeRef(config.endCell())
    .storeDict(null).storeRef(pending).storeUint(0,64).storeCoins(0n).endCell();
}
export function setConfigBody({ treasury, mintFee, placementFee, saleBps, mintPaused = false, offersPaused = false }) {
  checkEconomics(treasury,saleBps);
  return op(0x43464732).storeCoins(mintFee).storeCoins(placementFee).storeUint(saleBps,16)
    .storeAddress(treasury).storeBit(mintPaused).storeBit(offersPaused).endCell();
}
export const setItemTemplateBody = code => op(0x544d5032).storeRef(code).endCell();
export function setValidatorBody(address) {
  if (address.workChain !== 0) throw Error('Use a basechain validator address');
  return op(0x56414c32).storeAddress(address).endCell();
}
export const reclaimBody = seq => op(0x45585021).storeUint(seq,64).endCell();
export const retryAckBody = id => op(0x52545232).storeUint(id,256).endCell();
export const nominateAdminBody = addr => op(0x41444d2b).storeAddress(addr).endCell();
export const acceptAdminBody = () => op(0x41444d21).endCell();
export const mintBody = (art,{revision,handle}) => {
  if (!validName(handle)) throw Error(nameRule);
  return op(0x4d4e5432).storeUint(revision,64)
    .storeRef(beginCell().storeStringTail(handle).endCell()).storeRef(art).endCell();
};
export const offerKey = (buyer, { nonce, epoch, price, saleBps, treasury }) =>
  BigInt('0x' + beginCell().storeAddress(buyer).storeUint(nonce,64).storeUint(epoch,64)
    .storeCoins(price).storeUint(saleBps,16).storeAddress(treasury).endCell().hash().toString('hex'));
export const placeOfferBody = ({ id, nonce, epoch, revision, price }) =>
  op(0x4f464632).storeUint(id,256).storeUint(nonce,64).storeUint(epoch,64).storeUint(revision,64).storeCoins(price).endCell();
export const acceptOfferBody = key => op(0x41434332).storeUint(key,256).endCell();
export const cancelOfferBody = key => op(0x43414e32).storeUint(key,256).endCell();
