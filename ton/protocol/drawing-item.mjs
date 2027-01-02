import { Address, beginCell } from '@ton/core';
import { contentTree } from './drawing-validator.mjs';

export function artwork(bytes, name, width) {
  const content = contentTree(bytes, width);
  const descriptor = beginCell()
    .storeRef(beginCell().storeStringTail(name))
    .storeUint(bytes.length, 32)
    .storeBuffer(content.hash())
    .endCell();
  return { content, descriptor };
}

export function identity(collection, id, directory) {
  const data = beginCell().storeAddress(collection).storeUint(id, 256);
  if (directory) data.storeAddress(Address.parse(directory.issuers[Number(id >> 252n)]));
  return data.endCell();
}
export const activate = (issuance, id, owner, funding, template, descriptor, content) =>
  beginCell()
    .storeUint(0x494e5354, 32)
    .storeUint(issuance, 64)
    .storeUint(id, 256)
    .storeAddress(owner)
    .storeCoins(funding)
    .storeRef(template)
    .storeRef(descriptor)
    .storeRef(content)
    .endCell();
export const seal = (issuance, id) =>
  beginCell().storeUint(0x5345414c, 32).storeUint(issuance, 64).storeUint(id, 256).endCell();
