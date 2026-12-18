import { beginCell } from '@ton/core';

export function pricingData(admin,treasury,price) {
  if (admin.workChain || treasury.workChain) throw Error('Use basechain addresses');
  return beginCell().storeAddress(admin).storeAddress(treasury)
    .storeUint(1,64).storeCoins(price).storeBit(false).endCell();
}
export const policy = (treasury,price,paused) => beginCell().storeUint(0x504f4c59,32)
  .storeAddress(treasury).storeCoins(price).storeBit(paused).endCell();
export const acceptQuote = (controller,route,revision,draft) => beginCell().storeUint(0x51554f54,32)
  .storeAddress(controller).storeUint(route,64).storeUint(revision,64).storeRef(draft).endCell();
