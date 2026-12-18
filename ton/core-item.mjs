import { beginCell } from '@ton/core';
import { contentTree } from './core-validator.mjs';

export function artwork(bytes,name,width) {
  const content = contentTree(bytes,width);
  const descriptor = beginCell().storeRef(beginCell().storeStringTail(name))
    .storeUint(bytes.length,32).storeBuffer(content.hash()).endCell();
  return {content,descriptor};
}

export function drawingData({collection, id, issuance, owner, descriptor}) {
  return beginCell().storeAddress(collection).storeUint(id,256).storeUint(issuance,64)
    .storeAddress(owner).storeRef(descriptor).storeMaybeRef(null).endCell();
}
export const install = (issuance,content) => beginCell().storeUint(0x494e5354,32)
  .storeUint(issuance,64).storeRef(content).endCell();
export const seal = (issuance,id) => beginCell().storeUint(0x5345414c,32)
  .storeUint(issuance,64).storeUint(id,256).endCell();
