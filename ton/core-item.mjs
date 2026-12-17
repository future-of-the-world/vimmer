import { beginCell, Dictionary } from '@ton/core';
import { packVma } from './client.mjs';

export const pageBytes = 8192;
export function artwork(bytes, name) {
  const chunks = Dictionary.empty(Dictionary.Keys.Uint(16), Dictionary.Values.Cell());
  for (let at=0; at<bytes.length; at+=pageBytes) {
    chunks.set(chunks.size, packVma(bytes.subarray(at, at + pageBytes)));
  }
  if (!chunks.size) throw Error('Empty artwork');
  const commitment = beginCell().storeDict(chunks).endCell().hash();
  const descriptor = beginCell().storeRef(beginCell().storeStringTail(name).endCell())
    .storeUint(bytes.length,32).storeUint(chunks.size,16).storeBuffer(commitment).endCell();
  return { chunks, descriptor };
}

export function drawingData({collection, id, issuance, owner, descriptor}) {
  return beginCell().storeAddress(collection).storeUint(id,256).storeUint(issuance,64)
    .storeAddress(owner).storeBit(false).storeRef(descriptor).storeDict(null)
    .storeUint(0,16).storeUint(0,32).endCell();
}
export const upload = (issuance,index,chunk) => beginCell().storeUint(0x50414745,32)
  .storeUint(issuance,64).storeUint(index,16).storeRef(chunk).endCell();
export const seal = (issuance,id) => beginCell().storeUint(0x5345414c,32)
  .storeUint(issuance,64).storeUint(id,256).endCell();
