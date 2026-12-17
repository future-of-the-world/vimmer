import { beginCell } from '@ton/core';

const text = value => beginCell().storeStringTail(value).endCell();
export function registryData(admin,controller,itemCode) {
  const settings = beginCell().storeAddress(admin).storeAddress(null).storeAddress(controller)
    .storeRef(itemCode).storeRef(text('https://preview.vimmers.dev/')).storeRef(text('.webp')).endCell();
  return beginCell().storeRef(settings).storeUint(0,64).storeDict(null).storeDict(null).storeDict(null).endCell();
}

export const authorize = controller => beginCell().storeUint(0x4354524c,32).storeAddress(controller).endCell();
export const setPreview = (prefix,extension) => beginCell().storeUint(0x55524c21,32)
  .storeRef(text(prefix)).storeRef(text(extension)).endCell();
export const resume = id => beginCell().storeUint(0x52534d45,32).storeUint(id,256).endCell();
